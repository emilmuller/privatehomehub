//! What a device that is signed in asks the hub. Every request is signed with the key of the device, so that nobody else
//! can make it, whatever they have read.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use hub_crypto::device::DeviceKey;
use hub_protocol::{NewWay, ProblemCode, WayHome};
use reqwest::{Method, RequestBuilder, Response, header::AUTHORIZATION};
use serde::{Serialize, de::DeserializeOwned};

use crate::{
    Error, Hub,
    hub::{problem, read, url},
};

/// Cheap to clone.
#[derive(Clone)]
pub(crate) struct Line(Arc<Inner>);

struct Inner {
    hub: Hub,
    token: String,
    device_key: DeviceKey,
    nonce: Mutex<String>,
}

impl Line {
    pub fn new(hub: Hub, token: String, device_key: DeviceKey) -> Self {
        Self(Arc::new(Inner { hub, token, device_key, nonce: Mutex::default() }))
    }

    pub fn hub(&self) -> &Hub {
        &self.0.hub
    }

    pub fn token(&self) -> &str {
        &self.0.token
    }

    pub fn device_key(&self) -> &DeviceKey {
        &self.0.device_key
    }

    /// Tells the hub what this device is called on the network, and hears how to find the hub when it is not at home.
    pub async fn learn_way(&self) -> Result<(), Error> {
        let road = &self.hub().road;
        let Some(name) = road.name() else { return Ok(()) };
        let way = NewWay { device: name.name().to_vec().into() };
        let home: WayHome =
            read(self.send(false, Method::PUT, "/hub/way", |request| request.json(&way)).await?).await?;
        road.learn_place(home.place);
        Ok(())
    }

    pub async fn post<T: DeserializeOwned>(&self, path: &str, body: &impl Serialize) -> Result<T, Error> {
        read(self.send(false, Method::POST, path, |request| request.json(body)).await?).await
    }

    /// Sends a signed request and returns the reply if it is a success.
    ///
    /// `build` adds the body and may be called twice: when the hub's nonce has changed, the request is signed and sent
    /// again. That happens at most after a pause of five minutes or when the hub was restarted.
    pub async fn send(
        &self,
        is_large: bool,
        method: Method,
        path: &str,
        build: impl Fn(RequestBuilder) -> RequestBuilder,
    ) -> Result<Response, Error> {
        let mut retried = false;
        loop {
            let response = build(self.signed(is_large, method.clone(), path)).send().await?;
            if let Some(nonce) = response.headers().get("dpop-nonce").and_then(|nonce| nonce.to_str().ok()) {
                *self.nonce() = nonce.into();
            }
            if response.status().is_success() {
                return Ok(response);
            }
            match problem(response).await {
                Error::Refused(problem) if problem.code == ProblemCode::NewNonce && !retried => retried = true,
                error => return Err(error),
            }
        }
    }

    fn signed(&self, is_large: bool, method: Method, path: &str) -> RequestBuilder {
        let Inner { hub, token, device_key, .. } = &*self.0;
        let (http, address) = hub.road.now(is_large);
        let url = url(&address, path);
        // The signature covers the address without the query.
        let signed_url = url.split_once('?').map_or(url.as_str(), |(address, _)| address);
        let proof = device_key.sign(method.as_str(), signed_url, token, &self.nonce());
        http.request(method, url).header(AUTHORIZATION, format!("DPoP {token}")).header("DPoP", proof)
    }

    fn nonce(&self) -> MutexGuard<'_, String> {
        self.0.nonce.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
