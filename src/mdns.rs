use mdns_sd::{ServiceDaemon, ServiceInfo};
use thiserror::Error;

use crate::config::Config;

pub struct MdnsRegistration {
    daemon: ServiceDaemon,
    fullname: String,
}

#[derive(Debug, Error)]
pub enum MdnsError {
    #[error("mDNS error: {0}")]
    Mdns(#[from] mdns_sd::Error),
}

impl MdnsRegistration {
    pub fn register(config: &Config) -> Result<Self, MdnsError> {
        let daemon = ServiceDaemon::new()?;
        let properties = [
            ("name", config.service_name.as_str()),
            ("version", env!("CARGO_PKG_VERSION")),
        ];
        let service = ServiceInfo::new(
            "_wyoming._tcp.local.",
            &config.service_name,
            &config.mdns_hostname,
            config.mdns_ip.to_string(),
            config.listen.port(),
            &properties[..],
        )?;
        let fullname = service.get_fullname().to_string();
        daemon.register(service)?;
        Ok(Self { daemon, fullname })
    }
}

impl Drop for MdnsRegistration {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.fullname);
        let _ = self.daemon.shutdown();
    }
}
