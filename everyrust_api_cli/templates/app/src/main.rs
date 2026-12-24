use std::process::ExitCode;

#[tokio::main]
async fn main() -> ExitCode {
    everyrust_api::run::<{{ name }}::Api>().await
}
