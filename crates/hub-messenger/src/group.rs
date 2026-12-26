//! The encryption of a chat: MLS (RFC 9420), where every device is a member of the group.
//!
//! Three things are simpler here than in most chat systems.
//!
//! - Nobody is ever added. A device of a member comes in by itself, through the door: a description of the group that
//!   is renewed with every change and sealed for the members ([`crate::envelope`]). A new computer has all chats at
//!   once, even when nobody else is online.
//! - What the chat is, such as its name and members, is part of the group ([`ChatState`]).
//! - The hub puts everything in one order and only takes what is sealed for the current epoch, so keys of earlier
//!   epochs can be deleted at once.

use std::collections::HashMap;
use std::time::Duration;

use hub_crypto::account::AccountKey;
use hub_protocol::chats::{Change, PublicIdentity};
use hub_tasks::Instant;
use openmls::prelude::{
    BasicCredential, Capabilities, Ciphersuite, CredentialType, CredentialWithKey, Extension, ExtensionType,
    Extensions, GroupContext, GroupId, LeafNodeIndex, LeafNodeLifetimePolicy, LeafNodeParameters, MlsGroup,
    MlsGroupCreateConfig, MlsGroupJoinConfig, MlsMessageBodyIn, MlsMessageIn, MlsMessageOut,
    PURE_CIPHERTEXT_WIRE_FORMAT_POLICY, ProcessedMessageContent, ProtocolVersion, RequiredCapabilitiesExtension,
    Sender, SenderRatchetConfiguration, UnknownExtension,
    tls_codec::{Deserialize as _, Serialize as _},
};
use openmls_libcrux_crypto::Provider;
use openmls_traits::{
    OpenMlsProvider,
    crypto::OpenMlsCrypto,
    signatures::{Signer, SignerError},
    types::SignatureScheme,
};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::{
    Error,
    envelope::{self, Purpose},
    identity::{Address, Certificate, Identity},
    state::ChatState,
};

/// Keys are exchanged with ML-KEM-768 and X25519 together, messages are encrypted with 256 bits, and signatures are
/// ML-DSA. A quantum computer would not help with any of it.
pub const SUITE: Ciphersuite = Ciphersuite::MLS_128_MLKEM768X25519_CHACHA20POLY1305_SHA384_MLDSA44;

/// Where [`ChatState`] is in the group. From the range that MLS leaves to applications.
const STATE: u16 = 0xF0C1;

/// Messages are filled up to a multiple of this, so that their length says little.
const PADDING: usize = 128;

/// One device and all groups it is in.
pub struct Device {
    pub(crate) provider: Provider,
    pub identity: Identity,
    pub certificate: Certificate,
    signer: DeviceSigner,
    public_key: Vec<u8>,
    groups: HashMap<Uuid, MlsGroup>,
    /// The keys to signals from before the last changes of each group, which may still be on their way, and when each
    /// change was.
    before: HashMap<Uuid, Vec<(Instant, u64, Secret)>>,
    /// Which epoch each group is in, as the hub calls it: the number of the letter that began it. The group itself only
    /// counts its changes, and a hub that was restored from a backup may come to the same count with other changes.
    epochs: HashMap<Uuid, u64>,
}

/// Something only the devices of one epoch know.
pub type Secret = Zeroizing<[u8; 32]>;

const SIGNALS: &str = "private home hub signals v1";
/// The hub forgets signals after this long.
const ON_THE_WAY: Duration = Duration::from_secs(60);
const CALLS: &str = "private home hub calls v1";

struct DeviceSigner(Vec<u8>);

impl Signer for DeviceSigner {
    fn sign(&self, payload: &[u8]) -> Result<Vec<u8>, SignerError> {
        let crypto = openmls_libcrux_crypto::CryptoProvider::new().map_err(SignerError::CryptoError)?;
        crypto.sign(self.signature_scheme(), payload, &self.0).map_err(SignerError::CryptoError)
    }

    fn signature_scheme(&self) -> SignatureScheme {
        SUITE.signature_algorithm()
    }
}

/// A letter that changes the group, and what the hub has to know about it.
pub struct Changed {
    pub data: Vec<u8>,
    pub change: Change,
}

/// What a letter turned out to be.
#[derive(Debug)]
pub enum Opened {
    Message {
        from: Address,
        device: Uuid,
        data: Vec<u8>,
    },
    /// The group changed. [`Device::state`] says what it is like now. That is the same if only devices or keys changed.
    Changed {
        by: Address,
        before: Box<ChatState>,
    },
    /// This device is not in the chat any more.
    Removed,
}

/// The key pair of a new device, private half first.
pub fn new_device_keys() -> Result<(Vec<u8>, Vec<u8>), Error> {
    let crypto = openmls_libcrux_crypto::CryptoProvider::new().map_err(|_| Error::Keys)?;
    crypto.signature_key_gen(SUITE.signature_algorithm()).map_err(|_| Error::Keys)
}

impl Device {
    pub fn new(
        address: Address,
        device: Uuid,
        account_key: &AccountKey,
        (private_key, public_key): (Vec<u8>, Vec<u8>),
    ) -> Result<Self, Error> {
        let provider = Provider::new().map_err(|_| Error::Keys)?;
        let identity = Identity::new(provider.crypto(), address, account_key)?;
        let certificate = identity.certify(device, &public_key);
        Ok(Self {
            provider,
            identity,
            certificate,
            signer: DeviceSigner(private_key),
            public_key,
            groups: HashMap::new(),
            before: HashMap::new(),
            epochs: HashMap::new(),
        })
    }

    /// What this device knows, and a few numbers that nobody does. That there are always some of those makes sure that
    /// every app can live with those of newer ones.
    fn capabilities(&self) -> Capabilities {
        Capabilities::new(
            Some(&[ProtocolVersion::Mls10]),
            Some(&[SUITE]),
            Some(&[ExtensionType::Unknown(STATE)]),
            None,
            Some(&[CredentialType::Basic]),
        )
        .with_grease(self.provider.rand())
    }

    fn credential(&self) -> CredentialWithKey {
        CredentialWithKey {
            credential: BasicCredential::new(self.certificate.to_bytes()).into(),
            signature_key: self.public_key.clone().into(),
        }
    }

    fn group(&mut self, chat: Uuid) -> Result<&mut MlsGroup, Error> {
        use std::collections::hash_map::Entry;
        Ok(match self.groups.entry(chat) {
            Entry::Occupied(group) => group.into_mut(),
            Entry::Vacant(place) => {
                let group = MlsGroup::load(self.provider.storage(), &group_id(chat)).map_err(broken)?;
                place.insert(group.ok_or(Error::NotInChat)?)
            }
        })
    }

    /// A key that every device in the chat works out for itself, for as long as the group stays as it is.
    fn secret(&mut self, chat: Uuid, purpose: &str, context: &[u8]) -> Result<Secret, Error> {
        self.group(chat)?;
        let group = self.groups.get(&chat).ok_or(Error::NotInChat)?;
        let secret = group.export_secret(self.provider.crypto(), purpose, context, 32).map_err(broken)?;
        let secret = secret.as_slice().try_into().map_err(|_| Error::Keys)?;
        Ok(Zeroizing::new(secret))
    }

    /// The key to a call in this chat, and after how many changes of the group.
    pub fn call_key(&mut self, chat: Uuid, call: Uuid) -> Result<(u64, Secret), Error> {
        Ok((self.changes(chat)?, self.secret(chat, CALLS, call.as_bytes())?))
    }

    /// The key to signals, and the epoch it belongs to.
    pub fn signal_key(&mut self, chat: Uuid) -> Result<(u64, Secret), Error> {
        Ok((self.epoch(chat)?, self.secret(chat, SIGNALS, chat.as_bytes())?))
    }

    /// The same for an epoch that may have ended a moment ago.
    pub fn signal_key_of(&mut self, chat: Uuid, epoch: u64) -> Result<Secret, Error> {
        let (now, secret) = self.signal_key(chat)?;
        if now == epoch {
            return Ok(secret);
        }
        let before = self.before.get(&chat).and_then(|all| all.iter().find(|(_, before, _)| *before == epoch));
        before.map(|(.., secret)| secret.clone()).ok_or(Error::Forged("something from another time"))
    }

    /// Right before the group changes.
    fn remember_signal_key(&mut self, chat: Uuid) {
        if let Ok(secret) = self.signal_key(chat) {
            self.keep_signal_key(chat, secret);
        }
    }

    fn keep_signal_key(&mut self, chat: Uuid, (epoch, secret): (u64, Secret)) {
        let all = self.before.entry(chat).or_default();
        // Right after a chat begins, it changes a few times in a second.
        all.retain(|(ended, ..)| ended.elapsed() < ON_THE_WAY);
        all.push((Instant::now(), epoch, secret));
    }

    /// The public key of a device.
    pub fn sender(&mut self, chat: Uuid, address: Address, device: Uuid) -> Result<Vec<u8>, Error> {
        for leaf in self.group(chat)?.members() {
            let certificate = certificate(leaf.credential.serialized_content())?;
            if (certificate.address, certificate.device) == (address, device) {
                return Ok(leaf.signature_key);
            }
        }
        Err(Error::NotInChat)
    }

    pub fn is_in(&mut self, chat: Uuid) -> bool {
        self.group(chat).is_ok_and(|group| group.is_active())
    }

    /// How often the group has changed.
    pub fn changes(&mut self, chat: Uuid) -> Result<u64, Error> {
        Ok(self.group(chat)?.epoch().as_u64())
    }

    /// The epoch the group is in. No hub takes something for epoch zero, unless it is the first one.
    pub fn epoch(&mut self, chat: Uuid) -> Result<u64, Error> {
        self.group(chat)?;
        Ok(self.epochs.get(&chat).copied().unwrap_or(0))
    }

    /// Notes the number of the letter after which the group is as it is now.
    pub fn set_epoch(&mut self, chat: Uuid, epoch: u64) {
        self.epochs.insert(chat, epoch);
    }

    pub fn state(&mut self, chat: Uuid) -> Result<ChatState, Error> {
        state_in(self.group(chat)?.extensions())
    }

    /// Everybody's devices in the chat.
    pub fn devices(&mut self, chat: Uuid) -> Result<Vec<(Address, Uuid)>, Error> {
        let certificates = self.group(chat)?.members().map(|leaf| certificate(leaf.credential.serialized_content()));
        certificates.map(|certificate| certificate.map(|it| (it.address, it.device))).collect()
    }

    /// Whether this device is in the chat a second time, from before it lost its memory.
    pub fn has_old_self(&mut self, chat: Uuid) -> Result<bool, Error> {
        let me = self.certificate.device;
        Ok(self.devices(chat)?.iter().filter(|(_, device)| *device == me).count() > 1)
    }

    /// Starts a chat with only this device in it.
    pub fn create(&mut self, chat: Uuid, state: &ChatState) -> Result<Change, Error> {
        let config = MlsGroupCreateConfig::builder()
            .ciphersuite(SUITE)
            .wire_format_policy(PURE_CIPHERTEXT_WIRE_FORMAT_POLICY)
            .padding_size(PADDING)
            .max_past_epochs(0)
            .use_ratchet_tree_extension(true)
            .sender_ratchet_configuration(ratchet())
            .capabilities(self.capabilities())
            .with_group_context_extensions(extensions(state)?)
            .build();
        let group =
            MlsGroup::new_with_group_id(&self.provider, &self.signer, &config, group_id(chat), self.credential())
                .map_err(broken)?;
        let info = group.export_group_info(self.provider.crypto(), &self.signer, true).map_err(broken)?;
        self.groups.insert(chat, group);
        self.change(chat, state, info.tls_serialize_detached().map_err(broken)?, vec![self.certificate.device])
    }

    fn change(&self, chat: Uuid, state: &ChatState, info: Vec<u8>, devices: Vec<Uuid>) -> Result<Change, Error> {
        let door = envelope::seal(self.provider.crypto(), Purpose::Door, chat, &state.members, &info)?;
        let expected = state.asked.iter().filter_map(|asked| Some(asked.ai.as_ref()?.address)).collect();
        Ok(Change { door, members: state.addresses(), devices, expected })
    }

    /// Comes into a chat through its door. If the hub refuses the letter, call [`Device::forget`] and try again.
    pub fn join(
        &mut self,
        chat: Uuid,
        data: &hub_protocol::Bytes,
        key: &hub_protocol::Bytes,
    ) -> Result<Changed, Error> {
        self.forget(chat)?;
        let info = envelope::open(self.provider.crypto(), Purpose::Door, chat, &self.identity, data, key)?;
        let MlsMessageBodyIn::GroupInfo(info) = MlsMessageIn::tls_deserialize_exact(&info).map_err(broken)?.extract()
        else {
            return Err(Error::Forged("a door that leads nowhere"));
        };
        let config = MlsGroupJoinConfig::builder()
            .wire_format_policy(PURE_CIPHERTEXT_WIRE_FORMAT_POLICY)
            .padding_size(PADDING)
            .max_past_epochs(0)
            .use_ratchet_tree_extension(true)
            .sender_ratchet_configuration(ratchet())
            .build();
        // How long somebody else's first keys are meant to last says nothing here. Members change them regularly.
        let verified = MlsGroup::external_commit_builder()
            .with_config(config)
            .leaf_node_lifetime_policy(LeafNodeLifetimePolicy::Skip)
            .verify_group(&self.provider, info)
            .map_err(broken)?;
        if verified.group_context().group_id() != &group_id(chat) {
            return Err(Error::Forged("the door of another chat"));
        }
        let state = state_in(verified.group_context().extensions())?;
        let me = state.member(self.identity.address).ok_or(Error::NotInChat)?;
        if me.identity != self.identity.public() {
            return Err(Error::OtherIdentity);
        }
        let capabilities = self.capabilities();
        let (group, bundle) = verified
            .build_group(&self.provider, self.credential())
            .map_err(broken)?
            .leaf_node_parameters(LeafNodeParameters::builder().with_capabilities(capabilities).build())
            .load_psks(self.provider.storage())
            .map_err(broken)?
            .create_group_info(true)
            .use_ratchet_tree_extension(true)
            .build(self.provider.rand(), self.provider.crypto(), &self.signer, |_| true)
            .map_err(broken)?
            .finalize(&self.provider)
            .map_err(broken)?;
        self.groups.insert(chat, group);
        self.check_devices(chat, &state)?;
        let (commit, _, info) = bundle.into_messages();
        self.changed(chat, &state, commit, info)
    }

    fn changed(
        &mut self,
        chat: Uuid,
        state: &ChatState,
        commit: MlsMessageOut,
        info: Option<MlsMessageOut>,
    ) -> Result<Changed, Error> {
        let info = info.ok_or(Error::Forged("no group info"))?.tls_serialize_detached().map_err(broken)?;
        let gone = self.leaving_with_pending(chat)?;
        let mut devices: Vec<Uuid> = Vec::new();
        for leaf in self.group(chat)?.members().filter(|leaf| !gone.contains(&leaf.index)) {
            let device = certificate(leaf.credential.serialized_content())?.device;
            if !devices.contains(&device) {
                devices.push(device);
            }
        }
        let data = commit.tls_serialize_detached().map_err(broken)?;
        Ok(Changed { data, change: self.change(chat, state, info, devices)? })
    }

    fn leaving_with_pending(&mut self, chat: Uuid) -> Result<Vec<LeafNodeIndex>, Error> {
        let pending = self.group(chat)?.pending_commit();
        Ok(pending
            .into_iter()
            .flat_map(|commit| commit.remove_proposals())
            .map(|it| it.remove_proposal().removed())
            .collect())
    }

    /// Every device in the group must belong to a member, and the member must have vouched for it.
    fn check_devices(&mut self, chat: Uuid, state: &ChatState) -> Result<(), Error> {
        for leaf in self.group(chat)?.members() {
            check_device(state, leaf.credential.serialized_content(), &leaf.signature_key)?;
        }
        Ok(())
    }

    /// Changes the chat, renews the keys of this device, and puts out devices that `keep` does not want and those of
    /// former members. The change waits until [`Device::confirm`] or [`Device::discard`].
    pub fn prepare(
        &mut self,
        chat: Uuid,
        state: &ChatState,
        keep: impl Fn(Address, Uuid) -> bool,
    ) -> Result<Changed, Error> {
        let mut removed = Vec::new();
        let this_device = self.certificate.device;
        let group = self.group(chat)?;
        let me = group.own_leaf_index();
        for leaf in group.members().filter(|leaf| leaf.index != me) {
            let certificate = certificate(leaf.credential.serialized_content())?;
            let is_old_self = certificate.device == this_device;
            // Also false for devices of somebody who has new keys by now.
            let is_a_members = check_device(state, leaf.credential.serialized_content(), &leaf.signature_key).is_ok();
            if is_old_self || !is_a_members || !keep(certificate.address, certificate.device) {
                removed.push(leaf.index);
            }
        }
        let is_new = self.state(chat)? != *state;
        let capabilities = self.capabilities();
        // Borrowed one by one, because the provider is needed while the group is changed.
        let Self { provider, signer, groups, .. } = self;
        let group = groups.get_mut(&chat).ok_or(Error::NotInChat)?;
        let mut builder = group
            .commit_builder()
            .force_self_update(true)
            .leaf_node_parameters(LeafNodeParameters::builder().with_capabilities(capabilities).build())
            .propose_removals(removed);
        if is_new {
            builder = builder.propose_group_context_extensions(extensions(state)?).map_err(broken)?;
        }
        let bundle = builder
            .load_psks(provider.storage())
            .map_err(broken)?
            .create_group_info(true)
            .use_ratchet_tree_extension(true)
            .build(provider.rand(), provider.crypto(), signer, |_| true)
            .map_err(broken)?
            .stage_commit(&*provider)
            .map_err(broken)?;
        let (commit, _, info) = bundle.into_messages();
        self.changed(chat, state, commit, info)
    }

    /// The hub took the change that was prepared.
    pub fn confirm(&mut self, chat: Uuid) -> Result<(), Error> {
        self.remember_signal_key(chat);
        let Self { provider, groups, .. } = self;
        groups.get_mut(&chat).ok_or(Error::NotInChat)?.merge_pending_commit(&*provider).map_err(broken)
    }

    /// Somebody else was faster.
    pub fn discard(&mut self, chat: Uuid) -> Result<(), Error> {
        self.group(chat)?;
        let Self { provider, groups, .. } = self;
        let group = groups.get_mut(&chat).ok_or(Error::NotInChat)?;
        group.clear_pending_commit(provider.storage()).map_err(broken)
    }

    pub fn forget(&mut self, chat: Uuid) -> Result<(), Error> {
        self.epochs.remove(&chat);
        if self.group(chat).is_ok() {
            let Self { provider, groups, .. } = self;
            if let Some(mut group) = groups.remove(&chat) {
                group.delete(provider.storage()).map_err(broken)?;
            }
        }
        Ok(())
    }

    /// Seals a message for everybody in the chat.
    pub fn seal(&mut self, chat: Uuid, data: &[u8]) -> Result<Vec<u8>, Error> {
        self.group(chat)?;
        let Self { provider, signer, groups, .. } = self;
        let group = groups.get_mut(&chat).ok_or(Error::NotInChat)?;
        let message = group.create_message(&*provider, signer, data).map_err(broken)?;
        message.tls_serialize_detached().map_err(broken)
    }

    /// Opens a letter from another device and takes over what it changes. `leaving` are members who want to go.
    pub fn open(&mut self, chat: Uuid, data: &[u8], leaving: &[Address]) -> Result<Opened, Error> {
        let before = self.state(chat)?;
        let signal_key = self.signal_key(chat)?;
        let Self { provider, groups, .. } = self;
        let group = groups.get_mut(&chat).ok_or(Error::NotInChat)?;
        let message = MlsMessageIn::tls_deserialize_exact(data).map_err(broken)?;
        let message = message.try_into_protocol_message().map_err(broken)?;
        let message = group.process_message(&*provider, message).map_err(broken)?;
        let author = certificate(message.credential().serialized_content())?;
        let comes_in = matches!(message.sender(), Sender::NewMemberCommit);
        let staged = match message.into_content() {
            ProcessedMessageContent::ApplicationMessage(message) => {
                return Ok(Opened::Message { from: author.address, device: author.device, data: message.into_bytes() });
            }
            ProcessedMessageContent::StagedCommitMessage(staged) => staged,
            _ => return Err(Error::Forged("a letter nobody would write")),
        };

        let after = state_in(staged.group_context().extensions())?;
        if staged.add_proposals().next().is_some() {
            return Err(Error::Forged("a device that did not come through the door"));
        }
        if comes_in && before != after {
            return Err(Error::Forged("a change by someone at the door"));
        }
        before.may_become(&after, author.address, leaving).map_err(|error| match error {
            Error::Forged(why) => Error::NotAllowed { why, by: author.address, changed: after.changed },
            other => other,
        })?;
        if let Some(leaf) = staged.update_path_leaf_node() {
            check_device(&after, leaf.credential().serialized_content(), leaf.signature_key().as_slice())?;
        }
        if staged.self_removed() {
            group.merge_staged_commit(&*provider, *staged).map_err(broken)?;
            return Ok(Opened::Removed);
        }
        // Whoever is not in the chat any more must have lost all devices with the same change.
        let gone: Vec<_> = staged.remove_proposals().map(|it| it.remove_proposal().removed()).collect();
        for leaf in group.members().filter(|leaf| !gone.contains(&leaf.index)) {
            check_device(&after, leaf.credential.serialized_content(), &leaf.signature_key)?;
        }
        group.merge_staged_commit(&*provider, *staged).map_err(broken)?;
        self.keep_signal_key(chat, signal_key);
        Ok(Opened::Changed { by: author.address, before: before.into() })
    }

    /// Signs something outside the group, as this device.
    pub fn sign(&self, message: &[u8]) -> Result<Vec<u8>, Error> {
        self.signer.sign(message).map_err(|_| Error::Keys)
    }

    pub fn public_key(&self) -> &[u8] {
        &self.public_key
    }
}

/// Checks something made with [`Device::sign`].
pub fn is_signed_by(
    crypto: &impl OpenMlsCrypto,
    identity: &PublicIdentity,
    certificate: &Certificate,
    device_key: &[u8],
    message: &[u8],
    signature: &[u8],
) -> bool {
    certificate.is_valid(identity, device_key)
        && crypto.verify_signature(SUITE.signature_algorithm(), message, device_key, signature).is_ok()
}

fn group_id(chat: Uuid) -> GroupId {
    GroupId::from_slice(chat.as_bytes())
}

fn broken(error: impl std::fmt::Display) -> Error {
    Error::Encryption(error.to_string())
}

fn ratchet() -> SenderRatchetConfiguration {
    // Letters arrive in order. Numbers can only be missing where a letter was sealed but never sent.
    SenderRatchetConfiguration::new(0, 10_000)
}

fn extensions(state: &ChatState) -> Result<Extensions<GroupContext>, Error> {
    let required = RequiredCapabilitiesExtension::new(&[ExtensionType::Unknown(STATE)], &[], &[CredentialType::Basic]);
    Extensions::try_from(vec![
        Extension::RequiredCapabilities(required),
        Extension::Unknown(STATE, UnknownExtension(state.to_bytes())),
    ])
    .map_err(broken)
}

fn state_in(extensions: &Extensions<GroupContext>) -> Result<ChatState, Error> {
    let state = extensions.unknown(STATE).ok_or(Error::Forged("a chat that says nothing about itself"))?;
    ChatState::from_bytes(&state.0)
}

fn certificate(credential: &[u8]) -> Result<Certificate, Error> {
    Certificate::from_bytes(credential)
}

fn check_device(state: &ChatState, credential: &[u8], device_key: &[u8]) -> Result<(), Error> {
    let certificate = certificate(credential)?;
    let member =
        state.member(certificate.address).ok_or(Error::Forged("a device of someone who is not in the chat"))?;
    if certificate.is_valid(&member.identity, device_key) {
        Ok(())
    } else {
        Err(Error::Forged("a device its owner did not vouch for"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{ChatKind, Member, MemberRole};
    use hub_protocol::{Bytes, HubKey, chats::Sealed, known::More};
    use jiff::Timestamp;
    use openmls::prelude::ProposalType;

    struct Person {
        key: AccountKey,
        address: Address,
    }

    impl Person {
        fn new() -> Self {
            let address = Address { home: HubKey([7; 32]), account: Uuid::new_v4() };
            Self { key: AccountKey::generate(), address }
        }

        fn device(&self) -> Device {
            Device::new(self.address, Uuid::new_v4(), &self.key, new_device_keys().unwrap()).unwrap()
        }

        fn member(&self, role: MemberRole) -> Member {
            Member {
                address: self.address,
                name: "Someone".into(),
                home: "Home".into(),
                identity: self.device().identity.public(),
                role,
                newer: Default::default(),
            }
        }
    }

    fn key_of(door: &Sealed, person: &Person) -> Option<Bytes> {
        door.keys.iter().find(|key| key.address == person.address).map(|key| key.key.clone())
    }

    fn join(device: &mut Device, chat: Uuid, door: &Sealed, person: &Person) -> Result<Changed, Error> {
        device.join(chat, &door.data, &key_of(door, person).ok_or(Error::NotInChat)?)
    }

    fn read(opened: Opened) -> String {
        match opened {
            Opened::Message { data, .. } => String::from_utf8(data).unwrap(),
            other => panic!("expected a message, got {other:?}"),
        }
    }

    #[test]
    fn a_chat_with_several_devices() {
        let (alice, bob, eve) = (Person::new(), Person::new(), Person::new());
        let chat = Uuid::new_v4();
        let state = ChatState {
            kind: ChatKind::Group,
            title: "Family".into(),
            emoji: String::new(),
            photo: None,
            members: vec![alice.member(MemberRole::Admin), bob.member(MemberRole::Member)],
            asked: Vec::new(),
            link: None,
            group: None,
            changed: Timestamp::now(),
            needs: Vec::new(),
            newer: Default::default(),
        };
        let mut alice_pc = alice.device();
        let door = alice_pc.create(chat, &state).unwrap().door;
        assert!(join(&mut eve.device(), chat, &door, &eve).is_err());

        // Bob comes in by himself, then his second device.
        let mut bob_pc = bob.device();
        let joined = join(&mut bob_pc, chat, &door, &bob).unwrap();
        assert!(
            matches!(alice_pc.open(chat, &joined.data, &[]).unwrap(), Opened::Changed { by, .. } if by == bob.address)
        );
        let mut bob_phone = bob.device();
        let joined = join(&mut bob_phone, chat, &joined.change.door, &bob).unwrap();
        assert_eq!(joined.change.devices.len(), 3);
        alice_pc.open(chat, &joined.data, &[]).unwrap();
        bob_pc.open(chat, &joined.data, &[]).unwrap();

        let letter = bob_phone.seal(chat, b"hello").unwrap();
        assert_eq!(read(alice_pc.open(chat, &letter, &[]).unwrap()), "hello");
        assert_eq!(read(bob_pc.open(chat, &letter, &[]).unwrap()), "hello");
        assert!(alice_pc.open(chat, &letter, &[]).is_err(), "a letter opens only once");

        // Bob is not an admin, so nobody accepts that he removes Alice.
        let only_bob = ChatState { members: vec![bob.member(MemberRole::Member)], ..state.clone() };
        let coup = bob_pc.prepare(chat, &only_bob, |_, _| true).unwrap();
        assert!(matches!(alice_pc.open(chat, &coup.data, &[]), Err(Error::NotAllowed { .. })));
        bob_pc.discard(chat).unwrap();

        // He may change the name. Alice's own change at the same moment loses.
        let renamed = ChatState { title: "The Bergs".into(), ..state.clone() };
        let change = bob_pc.prepare(chat, &renamed, |_, _| true).unwrap();
        alice_pc.prepare(chat, &state, |_, _| true).unwrap();
        bob_pc.confirm(chat).unwrap();
        alice_pc.discard(chat).unwrap();
        alice_pc.open(chat, &change.data, &[]).unwrap();
        bob_phone.open(chat, &change.data, &[]).unwrap();
        assert_eq!(alice_pc.state(chat).unwrap().title, "The Bergs");

        // Alice removes Bob, and he cannot come back or read on.
        let only_alice = ChatState { members: vec![alice.member(MemberRole::Admin)], ..renamed };
        let change = alice_pc.prepare(chat, &only_alice, |_, _| true).unwrap();
        assert_eq!(change.change.devices, [alice_pc.certificate.device]);
        alice_pc.confirm(chat).unwrap();
        assert!(matches!(bob_pc.open(chat, &change.data, &[]).unwrap(), Opened::Removed));
        assert!(join(&mut bob.device(), chat, &change.change.door, &bob).is_err());
        let secret = alice_pc.seal(chat, b"secret").unwrap();
        assert!(bob_pc.open(chat, &secret, &[]).is_err());
        assert!(bob_phone.open(chat, &secret, &[]).is_err());
    }

    #[test]
    fn a_device_that_forgot_everything_comes_back() {
        let alice = Person::new();
        let bob = Person::new();
        let chat = Uuid::new_v4();
        let members = vec![alice.member(MemberRole::Member), bob.member(MemberRole::Member)];
        let state = ChatState {
            kind: ChatKind::Direct,
            title: String::new(),
            emoji: String::new(),
            photo: None,
            members,
            asked: Vec::new(),
            link: None,
            group: None,
            changed: Timestamp::now(),
            needs: Vec::new(),
            newer: Default::default(),
        };
        let mut alice_pc = alice.device();
        let door = alice_pc.create(chat, &state).unwrap().door;
        let id = Uuid::new_v4();
        let new_bob = || Device::new(bob.address, id, &bob.key, new_device_keys().unwrap()).unwrap();
        let joined = join(&mut new_bob(), chat, &door, &bob).unwrap();
        alice_pc.open(chat, &joined.data, &[]).unwrap();

        let mut bob_pc = new_bob();
        let joined = join(&mut bob_pc, chat, &joined.change.door, &bob).unwrap();
        alice_pc.open(chat, &joined.data, &[]).unwrap();
        assert!(bob_pc.has_old_self(chat).unwrap());
        let tidied = bob_pc.prepare(chat, &state, |_, _| true).unwrap();
        assert_eq!(tidied.change.devices.len(), 2);
        bob_pc.confirm(chat).unwrap();
        assert!(!bob_pc.has_old_self(chat).unwrap());
        alice_pc.open(chat, &tidied.data, &[]).unwrap();
        assert_eq!(read(alice_pc.open(chat, &bob_pc.seal(chat, b"back").unwrap(), &[]).unwrap()), "back");
    }

    /// A newer app says that it can do things that nobody here has heard of, and has something in its leaf.
    fn from_the_future(device: &Device) -> LeafNodeParameters {
        const NEW: u16 = 0xF0C2;
        let known = device.capabilities();
        let capabilities = Capabilities::builder()
            .versions(vec![ProtocolVersion::Mls10, ProtocolVersion::Other(2)])
            .ciphersuites(vec![SUITE])
            .extensions([known.extensions(), &[ExtensionType::Unknown(NEW)]].concat())
            .proposals([known.proposals(), &[ProposalType::Custom(NEW)]].concat())
            .credentials([known.credentials(), &[CredentialType::Other(NEW)]].concat())
            .with_grease(device.provider.rand())
            .build();
        let extension = Extension::Unknown(NEW, UnknownExtension(b"something".to_vec()));
        LeafNodeParameters::builder()
            .with_capabilities(capabilities)
            .with_extensions(Extensions::single(extension).unwrap())
            .build()
    }

    #[test]
    fn a_newer_app_does_not_disturb_older_ones() {
        let (alice, bob) = (Person::new(), Person::new());
        let chat = Uuid::new_v4();
        let mut newer = More::new();
        newer.insert("io.github.anna.mood".into(), "good".into());
        let bob_there = Member { newer: newer.clone(), ..bob.member(MemberRole::Member) };
        let state = ChatState {
            kind: ChatKind::Group,
            title: "Family".into(),
            emoji: String::new(),
            photo: None,
            members: vec![alice.member(MemberRole::Admin), bob_there],
            asked: Vec::new(),
            link: None,
            group: None,
            changed: Timestamp::now(),
            needs: Vec::new(),
            newer: newer.clone(),
        };
        let (mut alice_pc, mut bob_pc) = (alice.device(), bob.device());
        let door = alice_pc.create(chat, &state).unwrap().door;
        let joined = join(&mut bob_pc, chat, &door, &bob).unwrap();
        alice_pc.open(chat, &joined.data, &[]).unwrap();

        let parameters = from_the_future(&bob_pc);
        let Device { provider, signer, groups, .. } = &mut bob_pc;
        let group = groups.get_mut(&chat).unwrap();
        let update = group.self_update(&*provider, signer, parameters).unwrap();
        alice_pc.open(chat, &update.into_commit().tls_serialize_detached().unwrap(), &[]).unwrap();
        bob_pc.confirm(chat).unwrap();

        // Both can go on, and an older app changes only what it knows.
        let renamed = ChatState { title: "The Bergs".into(), ..alice_pc.state(chat).unwrap() };
        let change = alice_pc.prepare(chat, &renamed, |_, _| true).unwrap();
        alice_pc.confirm(chat).unwrap();
        bob_pc.open(chat, &change.data, &[]).unwrap();
        let after = bob_pc.state(chat).unwrap();
        assert_eq!((after.title.as_str(), &after.newer, &after.members[1].newer), ("The Bergs", &newer, &newer));
        assert_eq!(read(alice_pc.open(chat, &bob_pc.seal(chat, b"hi").unwrap(), &[]).unwrap()), "hi");

        // And somebody who comes in later finds a leaf that is new to them.
        let joined = join(&mut alice.device(), chat, &change.change.door, &alice).unwrap();
        bob_pc.open(chat, &joined.data, &[]).unwrap();
    }
}
