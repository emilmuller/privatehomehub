use crate::{Extra, Files};

impl Extra {
    /// Its files, however long it takes.
    pub async fn get_sometime(self) -> Files {
        match self.files() {
            Some(files) => files,
            None => std::future::pending().await,
        }
    }
}
