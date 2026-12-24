use hub_release::Version;

/// What is new in one version. The text has a heading for each, with a list below it.
pub fn of(version: &Version, text: &str) -> Vec<String> {
    let mut news: Vec<String> = Vec::new();
    let heading = format!("## {version}");
    let lines = text.lines().skip_while(|line| line.trim_end() != heading).skip(1);
    for line in lines.take_while(|line| !line.starts_with("## ")) {
        match (line.strip_prefix("- "), news.last_mut()) {
            (Some(new), _) => news.push(new.trim().into()),
            (None, Some(last)) if !line.trim().is_empty() => {
                last.push(' ');
                last.push_str(line.trim());
            }
            _ => {}
        }
    }
    news
}
