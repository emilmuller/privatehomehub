//! Deletes what belonged to an account or a group for good. Only a backup brings it back.

use jiff::Timestamp;
use uuid::Uuid;

use crate::app::App;

/// Deletes everything that a removed account kept for itself, and then the account. It can be called again if it did not
/// get through. What this person shared with others stays, and so does the person.
pub async fn account(app: &App, user: Uuid) -> anyhow::Result<()> {
    // Whatever still brings something in comes first.
    app.sources.forget(user).await?;
    app.connectors.forget(user).await?;
    app.mail.forget(user).await?;
    app.messages.forget(user).await?;
    belongings(app, user).await?;
    let circles = app.private_homes.circles();
    circles.account_deleted(user).await?;
    app.vault.finish_deleting(user).await?;
    // Nobody could ever get to what is in these again.
    for circle in circles.expired(Timestamp::now()) {
        group(app, circle).await?;
    }
    Ok(())
}

/// Goes on with the accounts that were being deleted when the hub was switched off.
pub async fn go_on(app: App) {
    let begun = match app.vault.being_deleted().await {
        Ok(begun) => begun,
        Err(error) => return tracing::error!("Nobody knows which accounts were being deleted: {error}"),
    };
    for user in begun {
        if let Err(error) = account(&app, user).await {
            tracing::error!("An account could not be deleted: {error:#}");
        }
    }
}

/// Deletes a group with everything in it, also its chat. It can be called again if it did not get through.
pub async fn group(app: &App, id: Uuid) -> anyhow::Result<()> {
    app.messages.forget_group(id).await?;
    app.posts.forget_group(id).await?;
    belongings(app, id).await?;
    Ok(app.private_homes.circles().remove(id).await?)
}

/// What only one account, or only the people of one group, could see.
async fn belongings(app: &App, owner: Uuid) -> anyhow::Result<()> {
    // Which contacts only they could see is in the databases that go last.
    app.contacts.forget_owner(owner).await?;
    app.attachments.forget_owner(owner).await?;
    app.files.forget_owner(owner).await?;
    app.agents.forget_all_of(owner).await
}
