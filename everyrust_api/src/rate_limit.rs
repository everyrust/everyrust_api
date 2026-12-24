use std::{
    net::{IpAddr, Ipv6Addr, SocketAddr},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use axum::{
    extract::{ConnectInfo, Request},
    middleware::{Next, from_fn},
    response::{IntoResponse, Response},
};
use utoipa_axum::router::OpenApiRouter;

use crate::{Ctx, Error, Result};

/// How often one client can call some paths.
///
/// The whole app has a limit already, `rate_limit.per_minute` in `config.toml`. Add a stricter
/// one to paths that are expensive, or where someone could guess a password:
///
/// ```no_run
/// # use everyrust_api::prelude::*;
/// # fn routes() -> OpenApiRouter<Ctx> {
/// RateLimit::per_minute("reports", 5).on(OpenApiRouter::new())
/// # }
/// ```
///
/// It counts in the cache, so servers with the same Redis count together. A client is an IP
/// address. If the cache doesn't work, requests go through.
#[derive(Debug, Clone, Copy)]
pub struct RateLimit {
    name: &'static str,
    requests: u32,
    seconds: u64,
}

impl RateLimit {
    /// `name` keeps this limit apart from others.
    pub const fn per_minute(name: &'static str, requests: u32) -> Self {
        Self {
            name,
            requests,
            seconds: 60,
        }
    }

    pub const fn per_hour(name: &'static str, requests: u32) -> Self {
        Self {
            seconds: 3600,
            ..Self::per_minute(name, requests)
        }
    }

    /// Adds the limit to all paths of the router, together.
    pub fn on(self, router: OpenApiRouter<Ctx>) -> OpenApiRouter<Ctx> {
        router.route_layer(from_fn(move |request: Request, next: Next| {
            self.handle(request, next)
        }))
    }

    pub(crate) async fn handle(self, request: Request, next: Next) -> Response {
        let Some(ctx) = request.extensions().get::<Ctx>().cloned() else {
            return next.run(request).await;
        };
        let client = client(&request, ctx.config.server.trusted_proxies);
        match self.check(&ctx, client).await {
            Ok(()) => next.run(request).await,
            Err(error) => error.into_response(),
        }
    }

    async fn check(self, ctx: &Ctx, client: String) -> Result<()> {
        if !ctx.config.rate_limit.enabled {
            return Ok(());
        }
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let window = now / self.seconds;
        let key = format!("rate/{}/{client}/{window}", self.name);
        match ctx
            .cache
            .increment(&key, Duration::from_secs(self.seconds))
            .await
        {
            Ok(count) if count > u64::from(self.requests) => {
                Err(Error::TooManyRequests(self.seconds - now % self.seconds))
            }
            Ok(_) => Ok(()),
            Err(error) => {
                tracing::error!(%error, "can't count requests, so there is no limit");
                Ok(())
            }
        }
    }
}

/// Who sent a request.
fn client(request: &Request, proxies: usize) -> String {
    let address = if proxies > 0 {
        // Each proxy adds the address that it sees to the end. What is before that comes
        // from the client, and can be a lie.
        let all: Vec<&str> = request
            .headers()
            .get_all("x-forwarded-for")
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .map(str::trim)
            .collect();
        all.len()
            .checked_sub(proxies)
            .and_then(|i| all[i].parse().ok())
    } else {
        None
    };
    let address = address.or_else(|| {
        request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ConnectInfo(address)| address.ip())
    });
    match address.map(|a| a.to_canonical()) {
        // One customer usually has a whole /64.
        Some(IpAddr::V6(address)) => Ipv6Addr::from_bits(address.to_bits() >> 64 << 64).to_string(),
        Some(address) => address.to_string(),
        None => "unknown".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use axum::body::Body;

    use super::*;

    fn from(forwarded: &str, proxies: usize) -> String {
        let mut request = Request::new(Body::empty());
        let direct: SocketAddr = "10.0.0.1:1234".parse().unwrap();
        request.extensions_mut().insert(ConnectInfo(direct));
        request
            .headers_mut()
            .insert("x-forwarded-for", forwarded.parse().unwrap());
        client(&request, proxies)
    }

    #[test]
    fn a_client_can_not_pretend_to_be_another() {
        assert_eq!(from("1.1.1.1", 0), "10.0.0.1");
        assert_eq!(from("6.6.6.6, 1.1.1.1", 1), "1.1.1.1");
        assert_eq!(from("6.6.6.6, 1.1.1.1, 10.0.0.9", 2), "1.1.1.1");
        assert_eq!(from("nonsense", 1), "10.0.0.1");
    }

    #[test]
    fn addresses_of_one_customer_count_together() {
        assert_eq!(from("2001:db8:1:2:3::4", 1), "2001:db8:1:2::");
        assert_eq!(from("::ffff:1.1.1.1", 1), "1.1.1.1");
    }
}
