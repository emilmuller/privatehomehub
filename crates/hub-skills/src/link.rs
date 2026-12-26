//! What somebody pasted, and where that leads: links of repositories the way people copy them from a browser, the
//! commands from the instructions of a skill, and websites.

use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    Repository(Repository),
    /// A file, or a website that may say which skills it has.
    Web(Url),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    pub site: Site,
    /// With whose it is, such as `anthropics/skills`.
    pub name: String,
    /// The version and then the path, as they are in the link. Where one ends and the other begins is not in there,
    /// because the name of a branch can have slashes as well.
    pub within: Vec<String>,
    /// Only these, by their names.
    pub skills: Vec<String>,
}

/// Where people keep repositories.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Site {
    GitHub,
    GitLab,
    Codeberg,
    Bitbucket,
}

/// What can't stand in the path of an address as it is. Slashes can.
const NOT_IN_PATHS: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'\\')
    .add(b'`')
    .add(b'{')
    .add(b'}');
/// How commands say which skill they mean.
const WHICH: [&str; 2] = ["--skill", "-s"];
/// What a command has in it that adds something from a repository. The name of the repository follows somewhere.
const ADDING: [&str; 5] = ["skills add", "skills use", "skill install", "marketplace add", "skills install"];

impl Site {
    const ALL: [Self; 4] = [Self::GitHub, Self::GitLab, Self::Codeberg, Self::Bitbucket];

    fn host(self) -> &'static str {
        match self {
            Self::GitHub => "github.com",
            Self::GitLab => "gitlab.com",
            Self::Codeberg => "codeberg.org",
            Self::Bitbucket => "bitbucket.org",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::GitHub => "GitHub",
            Self::GitLab => "GitLab",
            Self::Codeberg => "Codeberg",
            Self::Bitbucket => "Bitbucket",
        }
    }
}

impl Repository {
    /// The account or the organization that it belongs to.
    pub fn owner(&self) -> &str {
        self.name.split('/').next().unwrap_or(&self.name)
    }

    /// The archive with everything in it. `version` is a branch, a tag or a commit.
    pub fn archive(&self, version: Option<&str>) -> String {
        let (name, version) = (&self.name, in_path(version.unwrap_or("HEAD")));
        let last = name.rsplit('/').next().unwrap_or(name);
        match self.site {
            Site::GitHub => format!("https://codeload.github.com/{name}/tar.gz/{version}"),
            Site::GitLab => {
                format!("https://gitlab.com/{name}/-/archive/{version}/{last}-{}.tar.gz", version.replace('/', "-"))
            }
            Site::Codeberg => format!("https://codeberg.org/{name}/archive/{version}.tar.gz"),
            Site::Bitbucket => format!("https://bitbucket.org/{name}/get/{version}.tar.gz"),
        }
    }

    /// One file, without the archive around it.
    pub fn file(&self, version: &str, path: &str) -> String {
        let (name, version, path) = (&self.name, in_path(version), in_path(path));
        match self.site {
            Site::GitHub => format!("https://raw.githubusercontent.com/{name}/{version}/{path}"),
            Site::GitLab => format!("https://gitlab.com/{name}/-/raw/{version}/{path}"),
            Site::Codeberg => format!("https://codeberg.org/{name}/raw/{version}/{path}"),
            Site::Bitbucket => format!("https://bitbucket.org/{name}/raw/{version}/{path}"),
        }
    }

    /// A page for people, which also leads back here.
    pub fn link(&self, version: Option<&str>, path: &str) -> String {
        let home = format!("https://{}/{}", self.site.host(), self.name);
        let version = match (version, path) {
            (None, "") => return home,
            (version, _) => in_path(version.unwrap_or("HEAD")),
        };
        let end = if path.is_empty() { String::new() } else { format!("/{}", in_path(path)) };
        match self.site {
            Site::GitHub => format!("{home}/tree/{version}{end}"),
            Site::GitLab => format!("{home}/-/tree/{version}{end}"),
            Site::Codeberg => format!("{home}/src/{version}{end}"),
            Site::Bitbucket => format!("{home}/src/{version}{end}"),
        }
    }
}

fn in_path(text: &str) -> String {
    utf8_percent_encode(text, NOT_IN_PATHS).to_string()
}

/// Where a text leads. `None` if it is no link and has none that says where a skill is.
pub fn read(text: &str) -> Option<Place> {
    let text = text.trim();
    if !text.contains(char::is_whitespace) {
        return one(text);
    }
    text.lines().find_map(command)
}

/// Whether two links lead to the same thing, in whatever version. The first part of what is within a repository is the
/// version, unless the name of a branch has slashes.
pub fn is_same(one: &str, other: &str) -> bool {
    let within = |at: &Repository| at.within.iter().skip(1).cloned().collect::<Vec<_>>();
    let is_same = |one: &Repository, other: &Repository| {
        one.site == other.site && one.name.eq_ignore_ascii_case(&other.name) && within(one) == within(other)
    };
    let read = |link: &str| if link.contains("://") { read(link) } else { None };
    match (read(one), read(other)) {
        (Some(Place::Repository(one)), Some(Place::Repository(other))) => is_same(&one, &other),
        _ => one == other,
    }
}

/// A command, such as `npx skills add anthropics/skills --skill pdf`.
fn command(line: &str) -> Option<Place> {
    let line = line.trim().trim_start_matches(['$', '>', '`']).trim_end_matches('`');
    let adding = ADDING.iter().find_map(|adding| line.find(adding).map(|at| &line[at + adding.len()..]))?;
    let mut words = shlex::split(adding)?.into_iter().peekable();
    let mut place = None;
    let mut skills = Vec::new();
    while let Some(word) = words.next() {
        if let Some((_, skill)) = word.split_once('=').filter(|(option, _)| WHICH.contains(option)) {
            skills.push(skill.to_owned());
        } else if WHICH.contains(&word.as_str()) {
            while let Some(skill) = words.next_if(|word| !word.starts_with('-')) {
                skills.push(skill);
            }
        } else if place.is_none() {
            place = one(&word);
        } else if !word.starts_with('-') && line.contains("skill install") {
            // Here the name comes without an option, and can have a version.
            skills.push(word.split('@').next().unwrap_or(&word).to_owned());
        }
    }
    let mut place = place?;
    if let Place::Repository(repository) = &mut place {
        repository.skills.extend(skills.into_iter().filter(|skill| skill != "*"));
    }
    Some(place)
}

fn one(word: &str) -> Option<Place> {
    let word = word.trim_matches(['<', '>', '"', '\'', '`', ',']);
    if let Some(short) = short(word) {
        return Some(Place::Repository(short));
    }
    // People also copy what the address line shows.
    let is_bare = !word.contains("://") && word.split('/').next().is_some_and(is_a_host);
    let url = Url::parse(&if is_bare { format!("https://{word}") } else { word.to_owned() }).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return None;
    }
    Some(repository(&url).map_or(Place::Web(url), Place::Repository))
}

fn is_a_host(word: &str) -> bool {
    word.rsplit_once('.').is_some_and(|(before, end)| {
        !before.is_empty() && end.len() >= 2 && end.chars().all(|c| c.is_ascii_alphabetic())
    })
}

/// `owner/repository`, and `owner/repository@skill`.
fn short(word: &str) -> Option<Repository> {
    let (name, skill) = word.split_once('@').map_or((word, None), |(name, skill)| (name, Some(skill)));
    let (owner, repository) = name.split_once('/')?;
    let is_name = |part: &str| {
        !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if !is_name(owner) || !is_name(repository) || owner.contains('.') || matches!(repository, "." | "..") {
        return None;
    }
    Some(Repository {
        site: Site::GitHub,
        name: format!("{owner}/{}", repository.trim_end_matches(".git")),
        within: Vec::new(),
        skills: skill.filter(|skill| !skill.is_empty()).map(str::to_owned).into_iter().collect(),
    })
}

fn repository(url: &Url) -> Option<Repository> {
    let host = url.host_str()?.trim_start_matches("www.");
    let parts: Vec<String> = url
        .path_segments()?
        .filter(|part| !part.is_empty())
        .map(|part| {
            let part = percent_decode_str(part).decode_utf8_lossy().into_owned();
            // It could lead to another repository than the one that people see in the link.
            (!part.contains(['/', '\\']) && !matches!(&*part, "." | "..")).then_some(part)
        })
        .collect::<Option<_>>()?;
    let take = |site, parts: &[String], within: &[String]| {
        let name = parts.join("/");
        let name = name.trim_end_matches(".git").to_owned();
        (parts.len() >= 2).then(|| Repository { site, name, within: within.to_vec(), skills: Vec::new() })
    };
    match host {
        "raw.githubusercontent.com" => {
            let within = parts.get(2..)?;
            let within = if within.starts_with(&["refs".into(), "heads".into()]) { &within[2..] } else { within };
            return take(Site::GitHub, &parts[..2], within);
        }
        // A list of skills. Behind it is always a repository.
        "skills.sh" => {
            let mut repository = take(Site::GitHub, parts.get(..2)?, &[])?;
            repository.skills.extend(parts.get(2).cloned());
            return Some(repository);
        }
        _ => {}
    }
    let site = Site::ALL.into_iter().find(|site| site.host() == host)?;
    match site {
        // Groups can have groups in them.
        Site::GitLab => {
            let end = parts.iter().position(|part| part == "-").unwrap_or(parts.len());
            take(site, &parts[..end], parts.get(end + 2..).unwrap_or_default())
        }
        Site::GitHub => {
            let is_inside = parts.get(2).is_some_and(|part| matches!(part.as_str(), "tree" | "blob" | "raw"));
            let within = if is_inside { &parts[3..] } else { &[] };
            // Everything else there, such as a release or an issue, is about the whole repository.
            take(site, parts.get(..2)?, within)
        }
        Site::Codeberg => {
            // `src/branch/main/…`, and in short `src/main/…`.
            let has_kind = parts.get(3).is_some_and(|part| matches!(part.as_str(), "branch" | "tag" | "commit"));
            let is_inside = parts.get(2).is_some_and(|part| matches!(part.as_str(), "src" | "raw"));
            let within = if is_inside { parts.get(if has_kind { 4 } else { 3 }..) } else { None };
            take(site, parts.get(..2)?, within.unwrap_or_default())
        }
        Site::Bitbucket => {
            let within = if parts.get(2).is_some_and(|part| part == "src") { parts.get(3..) } else { None };
            take(site, parts.get(..2)?, within.unwrap_or_default())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> (String, String, String) {
        match read(text) {
            Some(Place::Repository(at)) => {
                (format!("{:?} {}", at.site, at.name), at.within.join("/"), at.skills.join(" "))
            }
            Some(Place::Web(url)) => (url.to_string(), String::new(), String::new()),
            None => Default::default(),
        }
    }

    #[test]
    fn a_link_leads_to_the_same_thing_in_every_version() {
        let pdf = "https://github.com/anthropics/skills/tree/HEAD/skills/pdf";
        assert!(is_same(pdf, "https://github.com/anthropics/skills/tree/main/skills/pdf"));
        assert!(is_same(pdf, "https://github.com/Anthropics/Skills/blob/v2/skills/pdf"));
        assert!(is_same("https://github.com/a/b", "https://github.com/a/b/tree/main"));
        assert!(!is_same(pdf, "https://github.com/anthropics/skills/tree/main/skills/docx"));
        assert!(!is_same(pdf, "https://github.com/another/skills/tree/main/skills/pdf"));
        assert!(!is_same("https://example.org/#pdf", "https://example.org/#docx"));
        assert!(is_same("SKILL.md", "SKILL.md"));
    }

    #[test]
    fn every_way_to_say_where_a_skill_is_works() {
        let is = |text: &str, name: &str, within: &str, skills: &str| {
            assert_eq!(found(text), (name.into(), within.into(), skills.into()), "{text}");
        };
        let skills = "GitHub anthropics/skills";
        is("https://github.com/anthropics/skills", skills, "", "");
        is(" https://www.github.com/anthropics/skills.git ", skills, "", "");
        is("github.com/anthropics/skills/", skills, "", "");
        is("anthropics/skills", skills, "", "");
        is("anthropics/skills@pdf", skills, "", "pdf");
        is("https://skills.sh/anthropics/skills/pdf", skills, "", "pdf");
        is("https://github.com/anthropics/skills/tree/main/skills/pdf", skills, "main/skills/pdf", "");
        is(
            "https://github.com/anthropics/skills/blob/main/skills/pdf/SKILL.md",
            skills,
            "main/skills/pdf/SKILL.md",
            "",
        );
        is("https://raw.githubusercontent.com/anthropics/skills/refs/heads/main/a%20b.md", skills, "main/a b.md", "");
        is("https://github.com/anthropics/skills/issues/12", skills, "", "");
        is("$ npx skills add anthropics/skills --skill pdf docx -g", skills, "", "pdf docx");
        is("npx -y skills@latest add x", "", "", "");
        is("npx skills add https://github.com/anthropics/skills -s=pdf", skills, "", "pdf");
        is("gh skill install anthropics/skills pdf@v1.2", skills, "", "pdf");
        is("First do this:\n/plugin marketplace add anthropics/skills\nThen restart.", skills, "", "");
        is("https://gitlab.com/a/b/c/-/tree/main/x/y", "GitLab a/b/c", "main/x/y", "");
        is("https://codeberg.org/a/b/src/branch/main/x", "Codeberg a/b", "main/x", "");
        is("https://codeberg.org/a/b/src/main/x", "Codeberg a/b", "main/x", "");
        is("https://bitbucket.org/a/b/src/main/x", "Bitbucket a/b", "main/x", "");
        is("https://example.com/skills/pdf.zip", "https://example.com/skills/pdf.zip", "", "");
        is("docs.example.com", "https://docs.example.com/", "", "");
        for nothing in ["", "pdf", "a skill for letters", "file:///etc/passwd", "../secrets", "and/or this"] {
            is(nothing, "", "", "");
        }
    }

    #[test]
    fn a_link_to_a_part_of_a_repository_leads_back_to_it() {
        for site in Site::ALL {
            let name = "a/b".to_owned();
            let at = Repository { site, name, within: Vec::new(), skills: Vec::new() };
            assert!(at.archive(Some("main")).contains("main"));
            assert!(at.file("main", "x/y.md").ends_with("/main/x/y.md"));
            assert_eq!(found(&at.link(None, "")).1, "");
            assert_eq!(found(&at.link(None, "x/y")).1, "HEAD/x/y");
            assert_eq!(found(&at.link(Some("main"), "50% of#/a b.md")).1, "main/50% of#/a b.md");
        }
    }

    #[test]
    fn a_link_never_leads_to_another_repository_than_it_shows() {
        for within in ["x%2F..%2F..%2Fb", "x%5C..%5Cb"] {
            assert!(!matches!(read(&format!("https://github.com/a/b/tree/{within}")), Some(Place::Repository(_))));
        }
        // This one is an ordinary link to `c/d`, and people see that name.
        assert_eq!(found("https://github.com/a/b/%2e%2e/%2e%2e/c/d").0, "GitHub c/d");
    }
}
