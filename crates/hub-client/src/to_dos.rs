use hub_protocol::{
    notices::{Thing, ThingKind},
    to_dos::{JudgeTask, Listed, NewList, NewTask, TaskList, TickTask},
};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session, hub::read};

impl Session {
    /// Every list that somebody can add to, their own ones first.
    pub async fn task_lists(&self) -> Result<Vec<TaskList>, Error> {
        self.get("/to-dos/lists").await
    }

    /// Makes a list with everything that is on it from the beginning.
    pub async fn make_task_list(&self, new: &NewList) -> Result<Uuid, Error> {
        self.post("/to-dos/lists", new).await
    }

    /// What is on any list because of this.
    pub async fn tasks_of(&self, thing: &Thing) -> Result<Vec<Listed>, Error> {
        read(self.send(Method::GET, "/to-dos", |request| request.query(thing)).await?).await
    }

    /// What is on any list because of anything of this kind.
    pub async fn tasks_of_any(&self, kind: ThingKind) -> Result<Vec<Listed>, Error> {
        read(self.send(Method::GET, "/to-dos", |request| request.query(&[("kind", kind)])).await?).await
    }

    pub async fn add_task(&self, new: &NewTask) -> Result<Uuid, Error> {
        self.post("/to-dos", new).await
    }

    /// Marks a task as done, or not any more.
    pub async fn tick_task(&self, id: Uuid, is_done: bool) -> Result<(), Error> {
        self.send(Method::POST, &format!("/to-dos/{id}/tick"), |request| request.json(&TickTask { is_done }))
            .await
            .map(drop)
    }

    /// Says that something the hub found is nothing to do, or that it is after all.
    pub async fn judge_task(&self, id: Uuid, is_wrong: bool) -> Result<(), Error> {
        self.send(Method::POST, &format!("/to-dos/{id}/judge"), |request| request.json(&JudgeTask { is_wrong }))
            .await
            .map(drop)
    }

    /// Takes a task off its list again.
    pub async fn take_back_task(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/to-dos/{id}"), |request| request).await.map(drop)
    }
}
