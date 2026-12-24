use std::{any::Any, net::SocketAddr, time::Duration};

use anyhow::Context;
use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Request, State},
    http::{HeaderName, HeaderValue, Method, StatusCode, header},
    middleware::{Next, from_fn},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use tokio::net::TcpListener;
use tower_http::{
    catch_panic::CatchPanicLayer,
    compression::CompressionLayer,
    cors::{AllowOrigin, CorsLayer},
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, RequestId, SetRequestIdLayer},
    set_header::SetResponseHeaderLayer,
    timeout::TimeoutLayer,
    trace::TraceLayer,
};
use utoipa::openapi::{
    InfoBuilder, OpenApi,
    security::{HttpAuthScheme, HttpBuilder, SecurityScheme},
};

use crate::{App, Ctx, Error, RateLimit, Result, once};

const REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

/// What the API can do, for tools and for other programs.
pub(crate) fn openapi<A: App>() -> OpenApi {
    let mut api = A::routes().into_openapi();
    api.info = InfoBuilder::new()
        .title(A::NAME)
        .version(env_version())
        .build();
    api.components.get_or_insert_default().add_security_scheme(
        "token",
        SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Bearer).build()),
    );
    api
}

fn env_version() -> String {
    std::env::var("APP_VERSION").unwrap_or_else(|_| "1".to_owned())
}

/// The whole app as a service, with everything around the paths.
pub fn router<A: App>(ctx: Ctx) -> Result<Router> {
    let config = ctx.config.clone();
    let api = openapi::<A>();
    let yaml = api
        .to_yaml()
        .context("the description of the API can't be YAML")?;
    let (routes, _) = A::routes().split_for_parts();

    let mut routes = routes
        .route(
            "/openapi.json",
            get(move || {
                let api = api.clone();
                async move { Json(api) }
            }),
        )
        .route(
            "/openapi.yaml",
            get(move || {
                let yaml = yaml.clone();
                async move { ([(header::CONTENT_TYPE, "application/yaml")], yaml) }
            }),
        );
    if !config.environment.is_production() {
        routes = routes.route("/docs", get(|| async { Html(DOCS) }));
    }
    let limit = RateLimit::per_minute("all", config.rate_limit.per_minute);

    Ok(routes
        .layer(from_fn(move |request: Request, next: Next| {
            limit.handle(request, next)
        }))
        // Not limited: these are for the platform that runs the app.
        .route("/health/live", get(|| async { StatusCode::NO_CONTENT }))
        .route("/health/ready", get(ready))
        .fallback(|| async { Error::NotFound })
        .method_not_allowed_fallback(|| async {
            Error::Status(
                StatusCode::METHOD_NOT_ALLOWED,
                "this path doesn't have this method".to_owned(),
            )
        })
        .layer(Extension(ctx.clone()))
        .layer(DefaultBodyLimit::max(config.server.body_limit))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(config.server.timeout),
        ))
        .layer(CatchPanicLayer::custom(panicked))
        .layer(CompressionLayer::new())
        .layer(cors(&config.server.cors_origins)?)
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        // Answers can be private.
        .layer(SetResponseHeaderLayer::if_not_present(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        ))
        .layer(PropagateRequestIdLayer::new(REQUEST_ID))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(|request: &Request| {
                    let id = request
                        .extensions()
                        .get::<RequestId>()
                        .and_then(|id| id.header_value().to_str().ok())
                        .unwrap_or_default();
                    // Without the query, which can have secrets.
                    tracing::info_span!(
                        "request",
                        method = %request.method(),
                        path = request.uri().path(),
                        id
                    )
                })
                .on_response(|response: &Response, time: Duration, _: &tracing::Span| {
                    tracing::info!(
                        status = response.status().as_u16(),
                        ms = u64::try_from(time.as_millis()).unwrap_or(u64::MAX),
                        "answered"
                    );
                }),
        )
        .layer(SetRequestIdLayer::new(REQUEST_ID, MakeRequestUuid))
        .with_state(ctx))
}

async fn ready(State(ctx): State<Ctx>) -> Result<StatusCode> {
    let check = async {
        sqlx::query("SELECT 1").execute(&ctx.db).await?;
        ctx.cache.check().await
    };
    match check.await {
        Ok(()) => Ok(StatusCode::NO_CONTENT),
        Err(error) => {
            tracing::error!(%error, "not ready");
            Err(Error::Status(
                StatusCode::SERVICE_UNAVAILABLE,
                "not ready".to_owned(),
            ))
        }
    }
}

// The layer wants a function that takes the box.
#[allow(clippy::needless_pass_by_value)]
fn panicked(panic: Box<dyn Any + Send>) -> Response {
    let reason = panic
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| panic.downcast_ref::<&str>().map(ToString::to_string))
        .unwrap_or_default();
    Error::Internal(anyhow::anyhow!("a handler panicked: {reason}")).into_response()
}

fn cors(origins: &[String]) -> Result<CorsLayer> {
    let origins = origins
        .iter()
        .map(|origin| origin.parse())
        .collect::<Result<Vec<HeaderValue>, _>>()
        .context("server.cors_origins has something that is not an origin")?;
    Ok(CorsLayer::new()
        .allow_origin(AllowOrigin::list(origins))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE, once::HEADER])
        .expose_headers([REQUEST_ID, header::RETRY_AFTER])
        .max_age(Duration::from_hours(1)))
}

pub(crate) async fn serve<A: App>(ctx: Ctx) -> Result<()> {
    let address = (ctx.config.server.host.clone(), ctx.config.server.port);
    let app = router::<A>(ctx.clone())?;
    let listener = TcpListener::bind(&address)
        .await
        .with_context(|| format!("could not use {}:{}", address.0, address.1))?;
    let address = listener.local_addr().context("no address")?;
    tracing::info!("{} listens on http://{address}", A::NAME);
    if !ctx.config.environment.is_production() {
        tracing::info!("the paths are at http://{address}/docs");
    } else if ctx.config.server.url.starts_with("http://localhost") {
        tracing::warn!(
            "APP_URL is not set, so links in mails go to {}",
            ctx.config.server.url
        );
    }
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(stop())
    .await
    .context("the server failed")?;

    tracing::info!("finishing what is left");
    if tokio::time::timeout(Duration::from_secs(20), ctx.tasks.finish())
        .await
        .is_err()
    {
        tracing::error!("some work after requests was not finished");
    }
    ctx.db.close().await;
    Ok(())
}

/// Waits until someone wants the app to stop.
async fn stop() {
    let interrupt = async {
        tokio::signal::ctrl_c().await.ok();
    };
    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = interrupt => {}
        () = terminate => {}
    }
}

const DOCS: &str = r#"<!doctype html>
<html lang="en">
  <head>
    <meta charset="utf-8">
    <meta name="viewport" content="width=device-width, initial-scale=1">
    <title>API</title>
  </head>
  <body>
    <script id="api-reference" data-url="/openapi.json"></script>
    <script src="https://cdn.jsdelivr.net/npm/@scalar/api-reference"></script>
  </body>
</html>
"#;
