use jiff::{SignedDuration, Timestamp, civil::Date};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Bytes, passkeys::PasskeyLoginFinish, recovery::RecoveryDetails};

/// What a hub tells anyone who asks, before they sign in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HubInfo {
    pub name: String,
    pub version: String,
    /// False until the first person has set the hub up.
    pub claimed: bool,
    /// Until then, whoever prepared this hub can tell by this that it is theirs, see [`crate::prepared`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<String>,
}

/// What somebody may do on the hub. None of them lets anybody see what is private to somebody else.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Whoever set the hub up. An administrator whom nobody can remove, and who says who the others are.
    Owner,
    /// Takes care of the hub: invites people, and manages its settings, updates, backups and connections.
    Administrator,
    /// A child whose parents look after the account. They decide who can find the child from other homes and whether
    /// photos are searched for their face, and help when the password is lost.
    Child,
    /// Also what only a later hub knows about, so that an older app never offers too much.
    #[serde(other)]
    Member,
}

impl Role {
    /// Whether they take care of the hub.
    pub fn is_in_charge(self) -> bool {
        matches!(self, Self::Owner | Self::Administrator)
    }
}

/// Makes somebody an administrator, or a member again.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct ChangeRole {
    pub role: Role,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkPurpose {
    /// Set up a new hub and become its owner.
    Claim,
    /// Create an account.
    Join,
    /// Choose a new password for an existing account.
    Recover,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InspectLink {
    pub secret: String,
}

/// What a link is for, so the app can show the right form.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkDetails {
    pub purpose: LinkPurpose,
    pub hub_name: String,
    /// The person the account will belong to, when already known.
    pub person_name: Option<String>,
    /// Set when the link recovers an existing account.
    pub username: Option<String>,
    /// The names of those who look after the account, if it is a child's.
    #[serde(default)]
    pub managed_by: Vec<String>,
    /// Set when it is a recovery code of the person themselves or of somebody they chose. They keep their account key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<RecoveryDetails>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewDevice {
    /// Such as `Emil-stationary`.
    pub name: String,
    /// Such as `windows`.
    pub platform: String,
    /// Uncompressed P-256 public key. Every later request is signed with its private half.
    pub public_key: Bytes,
    /// What the network layer calls it when it is not at home, so that it finds its way back from the first moment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub away: Option<Bytes>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterStart {
    pub secret: String,
    pub request: Bytes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterStarted {
    pub response: Bytes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterFinish {
    pub secret: String,
    /// Ignored when recovering an account.
    pub username: String,
    /// Name of the person behind the account. Ignored when recovering an account.
    pub person_name: String,
    /// New name for the hub. Only used when setting it up.
    pub hub_name: Option<String>,
    pub upload: Bytes,
    pub wrapped_account_key: Bytes,
    /// Whether the password is hard to guess, see [`LoginFinish::is_strong`].
    #[serde(default)]
    pub is_strong: bool,
    pub device: NewDevice,
    /// Whether it is still the account key that a recovery code has opened. Everything else that opens it goes on then.
    #[serde(default)]
    pub keeps_account_key: bool,
    /// With a recovery code, whether the person is signed out everywhere else. Any other link does that in any case.
    #[serde(default)]
    pub sign_out_others: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginStart {
    pub username: String,
    pub request: Bytes,
    pub device: NewDevice,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginStarted {
    pub login_id: Uuid,
    pub response: Bytes,
}

/// How somebody begins to choose a code that gets in on this device, in place of their password.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeStart {
    pub request: Bytes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeStarted {
    pub response: Bytes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeFinish {
    pub upload: Bytes,
}

/// The answer to a [`LoginStart`] with a code.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeLoginStarted {
    #[serde(flatten)]
    pub login: LoginStarted,
    /// How many tries are left if this code is wrong. The app finds that out by itself.
    pub left: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginFinish {
    pub login_id: Uuid,
    pub finalization: Bytes,
    /// Whether the password is hard to guess. Only such a one gets somebody in from the internet. The hub never sees
    /// it, so the app has to say that, and a page cannot.
    #[serde(default)]
    pub is_strong: Option<bool>,
}

/// What there is to know about a password.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PasswordState {
    pub changed_at: Timestamp,
    /// Whether it gets somebody in from the internet, see [`LoginFinish::is_strong`]. The hub only knows once somebody
    /// has typed it into an app.
    pub is_strong: Option<bool>,
}

/// How somebody who is signed in begins to choose another password.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewPasswordStart {
    pub request: Bytes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewPasswordStarted {
    pub response: Bytes,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewPasswordFinish {
    pub proof: Proof,
    pub upload: Bytes,
    /// The same account key as before, locked with the new password.
    pub wrapped_account_key: Bytes,
    /// For somebody whose old password others may know.
    pub sign_out_others: bool,
    /// Whether the new one is hard to guess, see [`LoginFinish::is_strong`].
    #[serde(default)]
    pub is_strong: bool,
}

/// Shows that it is still the person who signed in, and not somebody who found their computer open. Each one begins like
/// signing in.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "with", rename_all = "snake_case")]
pub enum Proof {
    Password(LoginFinish),
    Passkey(PasskeyLoginFinish),
    /// What follows from a recovery code that works, see [`crate::recovery`].
    RecoveryCode {
        proof: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedIn {
    pub token: String,
    pub wrapped_account_key: Bytes,
    /// Whether this user still has a code on this device.
    #[serde(default)]
    pub has_code: bool,
    pub me: Me,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Me {
    pub user_id: Uuid,
    pub username: String,
    pub role: Role,
    pub person: Person,
    pub device_id: Uuid,
    pub hub: HubInfo,
    /// Where else the hub can be reached, best first.
    #[serde(default)]
    pub addresses: Vec<String>,
}

/// Somebody the hub knows about. Having an account is optional.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    pub id: Uuid,
    pub name: String,
}

/// Somebody who chose a picture.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PersonPicture {
    pub person: Uuid,
    /// Another one whenever the picture is another one.
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonSummary {
    #[serde(flatten)]
    pub person: Person,
    pub account: Option<Account>,
    /// The day they were born, if somebody has said so.
    #[serde(default)]
    pub birthday: Option<Date>,
    /// Who looks after them. Without an account, administrators can as well.
    #[serde(default)]
    pub carers: Vec<Uuid>,
    /// Their account, if it was removed and can still be restored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<AccountRemoved>,
}

/// An account that nobody can sign in to any more.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountRemoved {
    pub username: String,
    pub at: Timestamp,
}

impl AccountRemoved {
    /// For so long, all that anybody can do is to restore it.
    const DAYS: i64 = 30;

    /// From then on, an administrator can delete it for good. It stays as long as nobody does.
    pub fn can_be_deleted_from(&self) -> Timestamp {
        self.at.saturating_add(SignedDuration::from_hours(Self::DAYS * 24)).unwrap_or(Timestamp::MAX)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub username: String,
    pub role: Role,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewPerson {
    pub name: String,
}

/// Everybody who looks after somebody from now on.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Carers {
    pub people: Vec<Uuid>,
}

/// Makes a link for somebody to create an account with.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct NewInvite {
    /// Whether whoever looks after them goes on doing that.
    pub is_child: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InviteCreated {
    pub link: String,
    pub expires_at: Timestamp,
}

/// What somebody is signed in with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    #[default]
    App,
    /// It only works for the assistant on its computer, and may not ask for anything else.
    Helper,
    /// A page, on a computer that may be somebody else's. It is signed out a few minutes after it is closed.
    Browser,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    pub id: Uuid,
    pub name: String,
    pub platform: String,
    #[serde(default)]
    pub kind: DeviceKind,
    pub signed_in_at: Timestamp,
    pub last_seen_at: Timestamp,
    /// True for the device asking.
    pub current: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewDeviceName {
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestorePointReason {
    /// Made by the hub on its own schedule.
    Automatic,
    /// Someone asked for it.
    Manual,
    /// The version that was replaced when an older restore point was brought back.
    BeforeRestore,
    /// Made by the hub just before the AI changed something that may be hard to undo.
    BeforeAiChange,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestorePoint {
    pub id: Uuid,
    pub label: String,
    pub reason: RestorePointReason,
    pub created_at: Timestamp,
    pub size_bytes: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewRestorePoint {
    pub label: String,
}
