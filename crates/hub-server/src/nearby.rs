use hub_protocol::{HubKey, NEARBY, NEARBY_KEY};
use mdns_sd::{Error, ServiceDaemon, ServiceInfo};

/// Tells other devices on the same network that there is a hub here, so that nobody has to type an address. It says
/// nothing about whose hub it is.
pub struct Sign(ServiceDaemon);

/// What the hub is called on the network at home. The rest of the name is `.local`.
pub fn name(key: HubKey) -> String {
    format!("homehub-{}", key.short().replace('-', "").to_lowercase())
}

/// What the computer with the hub is called there, for a browser.
pub fn names(key: HubKey) -> Vec<String> {
    let computer = gethostname::gethostname().into_string().unwrap_or_default().to_lowercase();
    let is_name = !computer.is_empty() && computer.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    let computer = is_name.then(|| [format!("{computer}.local"), computer]);
    std::iter::once(format!("{}.local", name(key))).chain(computer.into_iter().flatten()).collect()
}

impl Sign {
    pub fn put_up(key: HubKey, port: u16) -> Result<Self, Error> {
        let name = name(key);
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
