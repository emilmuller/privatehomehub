use bytes::Bytes;
use hub_protocol::{
    Audience,
    skills::{AddSkills, AddedSkill, FoundSkills, LookForSkills, Package, SkillFolder},
};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session, hub::read};

/// Skills and instructions that others wrote. See [`hub_protocol::skills`].
impl Session {
    /// What is behind a link, a command or a text that somebody has pasted, or what has this word in it.
    pub async fn look_for_skills(&self, text: &str) -> Result<FoundSkills, Error> {
        self.post("/packages/look", &LookForSkills { text: text.into() }).await
    }

    /// The same for a file on this computer: a text, or a zip file.
    pub async fn open_package(&self, name: &str, bytes: Vec<u8>) -> Result<Package, Error> {
        let bytes = Bytes::from(bytes);
        let send = |request: reqwest::RequestBuilder| request.query(&[("name", name)]).body(bytes.clone());
        read(self.send_large(Method::POST, "/packages/open", send).await?).await
    }

    /// What is written in one of the files of a skill. Nothing if it isn't a text.
    pub async fn package_file(&self, package: Uuid, path: &str) -> Result<Option<String>, Error> {
        let send = |request: reqwest::RequestBuilder| request.query(&[("path", path)]);
        read(self.send(Method::GET, &format!("/packages/{package}/file"), send).await?).await
    }

    /// Makes a page in the wiki of everything that somebody has picked.
    pub async fn add_skills(&self, package: Uuid, picked: &AddSkills) -> Result<Vec<AddedSkill>, Error> {
        self.post(&format!("/packages/{package}/add"), picked).await
    }

    /// The skill on this page as a folder with a `SKILL.md`, the way other programs take it.
    pub async fn skill_folder(&self, of: Audience, page: Uuid) -> Result<SkillFolder, Error> {
        self.get(&format!("/wiki/{of}/pages/{page}/skill")).await
    }

    /// The same folder in one file.
    pub async fn skill_zip(&self, of: Audience, page: Uuid) -> Result<Vec<u8>, Error> {
        let response = self.send(Method::GET, &format!("/wiki/{of}/pages/{page}/skill.zip"), |request| request).await?;
        Ok(response.bytes().await?.to_vec())
    }
}
