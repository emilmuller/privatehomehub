//! Which books there are, and who has them.

use std::collections::BTreeMap;

use crate::{Day, fee};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Book {
    pub title: String,
    /// Who has it, and until when.
    pub lent: Option<(String, Day)>,
}

#[derive(Debug, Default)]
pub struct Shelf {
    books: BTreeMap<u32, Book>,
}

impl Shelf {
    pub fn add(&mut self, number: u32, title: &str) {
        self.books.insert(number, Book { title: title.into(), lent: None });
    }

    pub fn lend(&mut self, number: u32, to: &str, due: Day) -> Result<(), String> {
        let book = self.books.get_mut(&number).ok_or("there is no such book")?;
        if let Some((who, _)) = &book.lent {
            return Err(format!("{who} has it"));
        }
        book.lent = Some((to.into(), due));
        Ok(())
    }

    /// What has to be paid.
    pub fn take_back(&mut self, number: u32, today: Day) -> Result<i64, String> {
        let book = self.books.get_mut(&number).ok_or("there is no such book")?;
        let (_, due) = book.lent.take().ok_or("nobody has it")?;
        Ok(fee(due, today))
    }

    pub fn late(&self, today: Day) -> impl Iterator<Item = &Book> {
        self.books.values().filter(move |book| book.lent.as_ref().is_some_and(|(_, due)| *due < today))
    }
}
