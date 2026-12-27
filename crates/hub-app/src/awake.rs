//! Keeps the computer awake for as long as somebody holds this.

pub struct KeepAwake(#[allow(dead_code, reason = "it only has to be there")] keepawake::KeepAwake);

impl KeepAwake {
    pub fn new(why: &str, screen: bool) -> Option<Self> {
        let built = keepawake::Builder::default()
            .display(screen)
            .idle(true)
            .reason(why)
            .app_name("Home Hub")
            .app_reverse_domain("com.privatehomehub.desktop")
            .create();
        built.inspect_err(|error| tracing::warn!(%error, "the computer may go to sleep meanwhile")).ok().map(Self)
    }
}
