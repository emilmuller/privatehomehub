//! A PostgreSQL for as long as something is tried out.

use std::path::PathBuf;

use hub_postgres::{Database, Engine};
use hub_search::Shelf;
use sqlx::PgPool;

pub struct Room {
    engine: Engine,
    folder: tempfile::TempDir,
}

fn programs() -> Option<PathBuf> {
    std::env::var_os("HOMEHUB_POSTGRES_PROGRAMS").map(PathBuf::from)
}

impl Room {
    pub async fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let engine = Engine::start(&folder.path().join("postgres"), programs().as_deref(), "admin").await.unwrap();
        Self { engine, folder }
    }

    /// The database with this name, which is made if it is not there.
    pub async fn database(&self, name: &str) -> PgPool {
        let admin = PgPool::connect_with(self.engine.admin().clone()).await.unwrap();
        // Nobody who has a shelf in the hub may do anything outside of it.
        let database = Database { name, role: name, password: "shelf", max_connections: 12 };
        database.ensure(&admin).await.unwrap();
        admin.close().await;
        database.pool(self.engine.admin())
    }

    pub async fn shelf(&self, name: &str) -> Shelf {
        Shelf::open(self.database(name).await).await.unwrap()
    }

    /// The computer goes off without notice, and on again.
    #[allow(dead_code, reason = "not everybody who has a room tries this out")]
    pub async fn lose_power(&mut self) {
        let (folder, programs) = (self.folder.path().join("postgres"), programs());
        Engine::halt(&folder, programs.as_deref()).await.unwrap();
        self.engine = Engine::start(&folder, programs.as_deref(), "admin").await.unwrap();
    }

    pub async fn end(self) {
        self.engine.stop().await.unwrap();
    }
}
