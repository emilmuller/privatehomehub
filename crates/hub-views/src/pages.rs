//! Which pages there are to open, the way this home and this person arranged them.

use hub_protocol::{
    Audience,
    customize::{Arrangement, BuiltIn, SCREEN, SETTINGS},
    screens::Screen,
};
use uuid::Uuid;

use crate::screens::{instead_of, with_page};

/// Something to open: a page that the app brings along, one that a program makes, or the settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// What it is called in an [`Arrangement`].
    pub key: String,
    pub name: String,
    /// The name it has where nobody changed it.
    pub usual_name: String,
    /// What it is for, in a few words.
    pub about: String,
    /// The name of an icon in `hub-icons`. `None` for the one that the app has for its own page.
    pub icon: Option<String>,
    /// Whether only this person has it.
    pub is_private: bool,
    pub is_hidden: bool,
    pub is: Is,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Is {
    /// The app brings it along, and its key is the id.
    BuiltIn,
    Screen(Uuid),
    Settings,
}

/// All of them in their order, with those that are hidden. `built_in` are the pages that this app has for whoever is
/// signed in, see [`PAGES`](hub_protocol::customize::PAGES), and `screens` everything that programs make.
pub fn pages(built_in: impl IntoIterator<Item = BuiltIn>, screens: &[Screen], arrangement: &Arrangement) -> Vec<Page> {
    let page = |key: String, usual_name: &str, about: &str, icon: Option<&str>, is| Page {
        name: arrangement.name(&key).unwrap_or(usual_name).to_owned(),
        usual_name: usual_name.to_owned(),
        about: about.to_owned(),
        icon: arrangement.icon(&key).or(icon).map(str::to_owned),
        is_private: false,
        is_hidden: arrangement.is_hidden(&key),
        is,
        key,
    };
    let ours = built_in.into_iter().map(|ours| {
        let about = instead_of(screens, ours.id).map_or(ours.about, |screen| &screen.about);
        page(ours.id.to_owned(), ours.name, about, None, Is::BuiltIn)
    });
    let made = with_page(screens).map(|screen| Page {
        is_private: screen.audience != Audience::Home,
        ..page(key_of(screen.id), &screen.name, &screen.about, Some(&screen.icon), Is::Screen(screen.id))
    });
    let mut all: Vec<Page> = ours.chain(made).collect();
    all.push(Page {
        name: "Settings".into(),
        icon: None,
        is_hidden: false,
        ..page(SETTINGS.into(), "Settings", "Appearance, security, AI and your hub", None, Is::Settings)
    });
    all.sort_by_cached_key(|page| (arrangement.place(&page.key), page.name.to_lowercase()));
    all
}

/// The key of the page of a program.
pub fn key_of(screen: Uuid) -> String {
    format!("{SCREEN}{screen}")
}

/// What has to change so that a page goes where another one is. `keys` are those of all pages in their order, with the
/// hidden ones. Everything between the two makes room, so that it lands where it was dropped.
pub fn moved(keys: impl IntoIterator<Item = String>, key: &str, there: &str) -> Arrangement {
    let mut order: Vec<String> = keys.into_iter().collect();
    let find = |wanted: &str| order.iter().position(|other| other == wanted);
    if let (Some(from), Some(to)) = (find(key), find(there)) {
        let it = order.remove(from);
        order.insert(to, it);
    }
    Arrangement { order, ..Default::default() }
}

#[cfg(test)]
mod tests {
    use hub_protocol::customize::{PAGES, PageChange};

    use super::*;

    fn screen(number: u128, name: &str) -> Screen {
        Screen {
            id: Uuid::from_u128(number),
            name: name.into(),
            icon: "basket".into(),
            about: format!("About {name}"),
            audience: Audience::Home,
            others: vec![],
            everything: None,
            page: true,
            element: None,
            adds: vec![],
            replaces: None,
            home: None,
            is_add_on: false,
        }
    }

    #[test]
    fn a_home_calls_and_sorts_its_pages_as_it_likes() {
        let groceries = screen(1, "Groceries");
        let instead = Screen { replaces: Some("weather".into()), ..screen(2, "Sailing weather") };
        let mut arrangement = Arrangement { order: vec!["wiki".into()], ..Default::default() };
        let change = PageChange { name: Some("Shopping".into()), icon: Some("cart".into()), hidden: None };
        arrangement.pages.insert(key_of(groceries.id), change);
        arrangement.pages.insert("mail".into(), PageChange { hidden: Some(true), ..Default::default() });
        let all = pages(PAGES.iter().copied(), &[groceries, instead], &arrangement);

        let find = |key: &str| all.iter().find(|page| page.key == key).unwrap();
        assert_eq!(all[0].name, "Wiki");
        assert_eq!(all.last().unwrap().is, Is::Settings);
        assert_eq!(all.len(), PAGES.len() + 2, "what stands in for a page of ours is no page more");
        assert_eq!(find("weather").about, "About Sailing weather");
        assert!(find("mail").is_hidden);
        let shopping = find(&key_of(Uuid::from_u128(1)));
        assert_eq!((&*shopping.name, &*shopping.usual_name), ("Shopping", "Groceries"));
        assert_eq!(shopping.icon.as_deref(), Some("cart"));
    }

    #[test]
    fn something_goes_where_somebody_drops_it() {
        let moved = |key: &str, there: &str| moved(["a", "b", "c"].map(str::to_owned), key, there).order.concat();
        assert_eq!(moved("a", "c"), "bca");
        assert_eq!(moved("c", "a"), "cab");
        assert_eq!(moved("b", "c"), "acb");
        assert_eq!(moved("a", "a"), "abc");
        assert_eq!(moved("a", "gone"), "abc");
    }
}
