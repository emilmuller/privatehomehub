use std::fmt;

use axum::{
    extract::{FromRef, FromRequestParts},
    http::{header::AUTHORIZATION, request::Parts},
};
use data_encoding::BASE64;
use hub_home::Doer;
use hub_protocol::{
    ProblemCode,
    apps::{Access, AreaInfo},
    normalize_username,
};
use hub_vault::AppOfUser;
use uuid::Uuid;

use crate::{ApiError, Gate};

/// A part of the hub that apps from elsewhere can use. A feature declares its own as a constant.
#[derive(Debug, Clone, Copy)]
pub struct Area {
    /// Part of what apps ask for, so it never changes.
    pub id: &'static str,
    pub name: &'static str,
    /// What an app can do there, in one sentence.
    pub about: &'static str,
    /// Whether apps can change something there, or only look.
    pub can_write: bool,
    /// What to add to the address of the hub in programs that want a complete one.
    pub path: Option<&'static str>,
}

impl Area {
    pub const fn read(&self) -> Permission {
        Permission { area: self.id, access: Access::Read }
    }

    pub const fn write(&self) -> Permission {
        Permission { area: self.id, access: Access::Write }
    }

    pub fn info(&self) -> AreaInfo {
        AreaInfo {
            id: self.id.into(),
            name: self.name.into(),
            about: self.about.into(),
            can_write: self.can_write,
            path: self.path.map(str::to_owned),
        }
    }
}

/// Written `calendar:read`, which is also its name as an OAuth scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Permission {
    pub area: &'static str,
    pub access: Access,
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let access = match self.access {
            Access::Read => "read",
            Access::Write => "write",
        };
        write!(f, "{}:{access}", self.area)
    }
}

/// An app that somebody else made, let in by one person.
///
/// Who that is stays hidden until [`may`](Self::may) has checked what is about to happen, so no route can forget to.
pub struct OutsideApp(AppOfUser);

/// The person an app works for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AppUser {
    pub app_id: Uuid,
    pub user_id: Uuid,
    pub person_id: Uuid,
    /// Whether the app may also see what only this person can see. If not, treat it as if it did not exist.
    pub private: bool,
}

impl OutsideApp {
    pub fn name(&self) -> &str {
        &self.0.name
    }

    pub fn may(&self, permission: Permission) -> Result<AppUser, ApiError> {
        let app = &self.0;
        if !app.allowed.includes(permission.area, permission.access) {
            return Err(ApiError::app_may_not(permission));
        }
        Doer::is(Some(app.person_id), false);
        Ok(AppUser { app_id: app.app_id, user_id: app.user_id, person_id: app.person_id, private: app.allowed.private })
    }
}

impl<S: Send + Sync> FromRequestParts<S> for OutsideApp
where
    Gate: FromRef<S>,
{
    type Rejection = ApiError;

    /// Takes a token as OAuth hands them out, or a password made for one app, with a username or as a token.
    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, ApiError> {
        let signed_out = || ApiError::new(ProblemCode::SignedOut, "Sign in with an app password");
        let value = parts.headers.get(AUTHORIZATION).and_then(|value| value.to_str().ok()).ok_or_else(signed_out)?;
        let (scheme, value) = value.split_once(' ').ok_or_else(signed_out)?;
        let (username, secret) = match scheme.to_ascii_lowercase().as_str() {
            "bearer" => (None, value.trim().to_owned()),
            "basic" => {
                let text = BASE64.decode(value.trim().as_bytes()).ok().and_then(|text| String::from_utf8(text).ok());
                let text = text.ok_or_else(signed_out)?;
                let (username, password) = text.split_once(':').ok_or_else(signed_out)?;
                (Some(normalize_username(username).map_err(|_| signed_out())?), password.to_owned())
            }
            _ => return Err(signed_out()),
        };
        let app = Gate::from_ref(state).vault().app_for_secret(&secret).await?.ok_or_else(signed_out)?;
        if username.is_some_and(|username| username != app.username) {
            return Err(signed_out());
        }
        Ok(Self(app))
    }
}
