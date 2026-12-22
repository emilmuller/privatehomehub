use hub_protocol::{HubKey, NEARBY, NEARBY_KEY};
use mdns_sd::{Error, ServiceDaemon, ServiceInfo};

/// Tells other devices on the same network that there is a hub here, so that nobody has to type an address. It says
/// nothing about whose hub it is.
pub struct Sign(ServiceDaemon);

impl Sign {
    pub fn put_up(key: HubKey, port: u16) -> Result<Self, Error> {
        let name = format!("homehub-{}", key.short().replace('-', "").to_lowercase());
        let host = format!("{name}.local.");
        let text = [(NEARBY_KEY, key.to_string())];
        let service =
            ServiceInfo::new(&format!("{NEARBY}.local."), &name, &host, "", port, &text[..])?.enable_addr_auto();
        let daemon = ServiceDaemon::new()?;
        daemon.register(service)?;
        Ok(Self(daemon))
    }
}

impl Drop for Sign {
    fn drop(&mut self) {
        let _ = self.0.shutdown();
    }
}
