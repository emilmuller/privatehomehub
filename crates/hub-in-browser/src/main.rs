fn main() {
    #[cfg(not(target_family = "wasm"))]
    gpui_kit::application().with_assets(hub_ui::Assets).run(hub_in_browser::open);
}
