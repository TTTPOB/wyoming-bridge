use clap::Parser;
use tracing::info;
use tracing_subscriber::{EnvFilter, fmt};
use wyoming_bridge::{
    config::{Args, Config},
    mdns::MdnsRegistration,
    server::{AppState, serve},
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    fmt()
        .with_env_filter(EnvFilter::from_default_env())
        .with_target(false)
        .init();

    let args = Args::parse();
    let config = Config::load(args)?;
    let _mdns = if config.advertise_mdns {
        let registration = MdnsRegistration::register(&config)?;
        info!(
            service = %config.service_name,
            port = config.listen.port(),
            "mDNS service advertised"
        );
        Some(registration)
    } else {
        None
    };

    serve(AppState::new(config).await?).await?;
    Ok(())
}
