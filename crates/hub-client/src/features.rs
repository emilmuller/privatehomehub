use hub_protocol::features::{
    EditFeature, FeatureRequest, FeatureState, Features, FollowIssue, IssueDraft, IssuePage, KnownIssue, NewIssue,
    SettleFeature,
};
use reqwest::Method;
use uuid::Uuid;

use crate::{Error, Session};

/// What is missing in the hub, see [`hub_protocol::features`].
impl Session {
    pub async fn features(&self) -> Result<Features, Error> {
        self.get("/features").await
    }

    pub async fn feature(&self, id: Uuid) -> Result<FeatureRequest, Error> {
        self.get(&format!("/features/{id}")).await
    }

    pub async fn add_feature(&self, feature: &EditFeature) -> Result<FeatureRequest, Error> {
        self.post("/features", feature).await
    }

    pub async fn change_feature(&self, id: Uuid, feature: &EditFeature) -> Result<FeatureRequest, Error> {
        self.put(&format!("/features/{id}"), feature).await
    }

    /// Brings back one that was deleted or changed, as it was.
    pub async fn restore_feature(&self, request: &FeatureRequest) -> Result<FeatureRequest, Error> {
        self.put(&format!("/features/{}/restore", request.id), request).await
    }

    pub async fn settle_feature(&self, id: Uuid, state: FeatureState) -> Result<FeatureRequest, Error> {
        self.put(&format!("/features/{id}/state"), &SettleFeature { state }).await
    }

    pub async fn remove_feature(&self, id: Uuid) -> Result<(), Error> {
        self.send(Method::DELETE, &format!("/features/{id}"), |request| request).await.map(drop)
    }

    /// The issue as it would be on GitHub. Nothing is sent.
    pub async fn issue_draft(&self, id: Uuid) -> Result<IssueDraft, Error> {
        self.get(&format!("/features/{id}/issue")).await
    }

    /// The page on which the person creates this issue.
    pub async fn issue_page(&self, id: Uuid, issue: &NewIssue) -> Result<IssuePage, Error> {
        self.post(&format!("/features/{id}/issue"), issue).await
    }

    /// Issues that ask for the same already. The hub reads the issues on GitHub for this.
    pub async fn similar_issues(&self, id: Uuid) -> Result<Vec<KnownIssue>, Error> {
        self.get(&format!("/features/{id}/similar")).await
    }

    /// Follows an issue that is there already, or none any more.
    pub async fn follow_issue(&self, id: Uuid, number: Option<u64>) -> Result<FeatureRequest, Error> {
        self.put(&format!("/features/{id}/issue"), &FollowIssue { number }).await
    }
}
