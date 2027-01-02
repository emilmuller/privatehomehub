use std::{
    net::{IpAddr, Ipv4Addr, SocketAddr},
    path::{Path, PathBuf},
};

use anyhow::Context;
use axum::Router;
use hub_homes::{About, Chosen, HowFar};
use hub_messages::{ForGuests, SERVERS};
use hub_protocol::{APPS_PORT, DEFAULT_PORT, WEB_PORT};
use hub_release::{RELEASES, Source};
use hub_web_address::WebAddress;
use sqlx::postgres::PgConnectOptions;
use url::Url;

const LISTEN: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), DEFAULT_PORT);
const APPS_LISTEN: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), APPS_PORT);

const WEB_LISTEN: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), WEB_PORT);

/// Settings that apply to every command.
#[derive(Debug, Clone, clap::Args)]
pub struct Config {
    /// Folder for everything the hub stores. Back this up to back up the hub.
    #[arg(long, env = "HOMEHUB_DATA", global = true, value_name = "FOLDER")]
    pub data: Option<PathBuf>,

    /// Address and port to listen on.
    #[arg(long, env = "HOMEHUB_LISTEN", global = true, default_value_t = LISTEN)]
    pub listen: SocketAddr,

    /// An address the hub can be reached at from elsewhere, such as hub.example.com:443. Can be given several times.
    #[arg(long = "address", env = "HOMEHUB_ADDRESS", global = true, value_delimiter = ',', value_name = "HOST:PORT")]
    pub addresses: Vec<String>,

    /// Relay that hubs of other homes, and your own devices when they are not at home, find this one through, such as
    /// https://relay.example.com, instead of the one that is chosen in the app. It only sees sealed packets. Can be given
    /// several times.
    #[arg(long = "relay", env = "HOMEHUB_RELAY", global = true, value_delimiter = ',', value_name = "URL")]
    pub relays: Vec<String>,

    /// Connect only with homes and devices on this very computer, to try things out. Nothing goes out into the internet
    /// for it.
    #[arg(long, env = "HOMEHUB_HOMES_ONLY_HERE", global = true)]
    pub homes_only_here: bool,

    /// Asks no server on the internet how the hub looks from outside. Guests can only take part in a call from the network
    /// at home then.
    #[arg(long, env = "HOMEHUB_GUESTS_ONLY_HERE", global = true)]
    pub guests_only_here: bool,

    /// Do not tell other devices on the same network that there is a hub here. They have to know its address then.
    #[arg(long, env = "HOMEHUB_UNLISTED", global = true)]
    pub unlisted: bool,

    /// Address and port for apps that somebody else made, such as calendar programs. This is not encrypted, so leave it
    /// on this computer and let something with a certificate, such as Tailscale Serve, lead there from elsewhere.
    #[arg(long, env = "HOMEHUB_APPS_LISTEN", global = true, default_value_t = APPS_LISTEN)]
    pub apps_listen: SocketAddr,

    /// Address and port where the hub answers browsers itself, with encryption, while somebody wants it to: from the
    /// network at home, and from the internet if the home's web address leads straight to the hub.
    #[arg(long, env = "HOMEHUB_WEB_LISTEN", global = true, default_value_t = WEB_LISTEN)]
    pub web_listen: SocketAddr,

    /// Who makes the certificate for an address that leads straight to the hub, instead of Let's Encrypt. It has to speak
    /// the same language (ACME).
    #[arg(long, env = "HOMEHUB_CERTIFICATES_FROM", global = true, hide = true, value_name = "URL")]
    pub certificates_from: Option<String>,

    /// The address that leads there from elsewhere, such as https://hub.example.com. Can be given several times.
    #[arg(
        long = "apps-address",
        env = "HOMEHUB_APPS_ADDRESS",
        global = true,
        value_delimiter = ',',
        value_name = "URL"
    )]
    pub apps_addresses: Vec<String>,

    /// The program that leads the internet to the hub with Tailscale, built from crates/hub-web-address/helper, instead
    /// of the one beside the hub.
    #[arg(long, env = "HOMEHUB_FUNNEL", global = true, hide = true, value_name = "FILE")]
    pub funnel: Option<PathBuf>,

    /// The app for browsers instead of the one beside the hub: a file that `homehub-release site` makes, or a folder that
    /// crates/hub-in-browser/build.sh makes.
    #[arg(long, env = "HOMEHUB_SITE", global = true, hide = true, value_name = "PATH")]
    pub site: Option<PathBuf>,

    /// Use this PostgreSQL (version 18 or newer) instead of the hub's own. The user must be allowed to create
    /// databases and roles.
    #[arg(long, env = "DATABASE_URL", global = true, hide_env_values = true, value_name = "URL")]
    pub database_url: Option<PgConnectOptions>,

    /// Folder with the programs of a PostgreSQL 19 (it has bin, lib and share in it) to run the hub's own database
    /// with. Without this, the hub downloads them once.
    #[arg(long, env = "HOMEHUB_POSTGRES_PROGRAMS", global = true, value_name = "FOLDER")]
    pub postgres_programs: Option<PathBuf>,

    /// Folder for the AI models that run on the hub itself. They are downloaded when they are first needed and do not
    /// have to be backed up.
    #[arg(long, env = "HOMEHUB_MODELS", global = true, value_name = "FOLDER")]
    pub models: Option<PathBuf>,

    /// Do not look at photos to find them by what they show. This saves a download of 1.5 GB and some work.
    #[arg(long, env = "HOMEHUB_NO_PHOTO_SEARCH", global = true)]
    pub no_photo_search: bool,

    /// Do not read what is written in photos and scans. Documents that contain text are still read.
    #[arg(long, env = "HOMEHUB_NO_PHOTO_READING", global = true)]
    pub no_photo_reading: bool,

    /// Do not transcribe recordings and videos. This saves a download of 700 MB and some work.
    #[arg(long, env = "HOMEHUB_NO_TRANSCRIPTION", global = true)]
    pub no_transcription: bool,

    /// Do not run a model that reads what texts mean. Only words are found then, unless the owner chooses a model on another
    /// computer. This saves a download of 240 MB and some work.
    #[arg(long, env = "HOMEHUB_NO_SEARCH_MODEL", global = true)]
    pub no_search_model: bool,

    /// Let the AI open web pages of this computer and of other devices at home. Off by default, because a web page
    /// could otherwise trick it into using them.
    #[arg(long, env = "HOMEHUB_ALLOW_LOCAL_WEB", global = true)]
    pub allow_local_web: bool,

    /// Where new versions come from: a project on GitHub, another web address with the same files, or a folder, such as
    /// on a memory stick. Whoever made a version has to have signed it, wherever it comes from.
    #[arg(long, env = "HOMEHUB_UPDATES_FROM", global = true, value_name = "ADDRESS OR FOLDER")]
    pub updates_from: Option<String>,

    /// Somebody keeps this hub running: it is started again when it ends, and can be replaced by a new version. Given by
    /// `homehub-background`.
    #[arg(long, global = true, hide = true)]
    pub kept: bool,

    /// Ask this address for the weather instead of Yr. It has to answer in the same way.
    #[arg(long, env = "HOMEHUB_WEATHER_SERVICE", global = true, hide = true, value_name = "URL")]
    pub weather_service: Option<String>,

    /// Ask this address for what electricity costs on the market instead of the real services. It has to answer in the same way.
    #[arg(long, env = "HOMEHUB_ELECTRICITY_SERVICE", global = true, hide = true, value_name = "URL")]
    pub electricity_service: Option<String>,

    /// Look for updates of Matter devices in this register instead of the one of the Connectivity Standards Alliance. It has
    /// to answer in the same way.
    #[arg(long, env = "HOMEHUB_DEVICE_REGISTER", global = true, hide = true, value_name = "URL")]
    pub device_register: Option<Url>,

    /// Plugins find this service at another address, such as `app.melcloud.com=http://127.0.0.1:8080`. It has to answer in the
    /// same way.
    #[arg(
        long = "plugin-service",
        env = "HOMEHUB_PLUGIN_SERVICES",
        value_delimiter = ',',
        global = true,
        hide = true,
        value_name = "HOST=URL"
    )]
    pub plugin_services: Vec<String>,

    /// Look for the logos of companies at this address instead of on their websites. The one of `shop.example` has to be
    /// in a folder with that name.
    #[arg(long, env = "HOMEHUB_LOGO_SERVICE", global = true, hide = true, value_name = "URL")]
    pub logo_service: Option<String>,

    /// Let people sign in at this address instead of at Google and others. It has to answer in the same way.
    #[arg(long, env = "HOMEHUB_SIGN_IN_SERVICE", global = true, hide = true, value_name = "URL")]
    pub sign_in_service: Option<String>,

    /// Look for issues at this address instead of at GitHub. It has to answer in the same way.
    #[arg(long, env = "HOMEHUB_ISSUE_SERVICE", global = true, hide = true, value_name = "URL")]
    pub issue_service: Option<String>,

    /// Let the AI open the made-up websites that this computer has on this port.
    #[arg(long, env = "HOMEHUB_PRETEND_WEB", global = true, hide = true, value_name = "PORT")]
    pub pretend_web: Option<u16>,

    /// Use these mail servers, as `127.0.0.1:1143/127.0.0.1:1587`, for made-up addresses such as `me@post.example`, and
    /// without encryption. The first one speaks IMAP and the second one SMTP. All other mailboxes are where they really
    /// are.
    #[arg(long, env = "HOMEHUB_MAIL_SERVICE", global = true, hide = true, value_name = "SERVERS")]
    pub mail_service: Option<String>,

    /// Address of a map of the world to use instead of the one of Protomaps. It has to be a PMTiles file with the same
    /// layers, on a web server that can send parts of it.
    #[arg(long, env = "HOMEHUB_MAP", global = true, hide = true, value_name = "URL")]
    pub map: Option<String>,

    /// Lets people sign in with a browser whatever their password is. Only for a home to try things out, because the page can
    /// be reached from the internet.
    #[arg(skip)]
    pub any_password_in_browsers: bool,

    /// Changes what other homes can ask for and what they hear of this hub, the way a newer version or a fork would. For
    /// tests.
    #[arg(skip)]
    pub between_homes: Option<fn(Router, About) -> (Router, About)>,
}

impl Config {
    /// How far the hub goes to be found by other homes, once somebody connects one, and by its own devices, once its
    /// owner wants that. `port` is a UDP port.
    pub(crate) fn how_far(&self, port: u16, relays: Chosen) -> HowFar {
        if self.homes_only_here { HowFar::ThisComputer { port } } else { HowFar::Internet { relays, port } }
    }

    /// How people without an account reach this hub.
    pub(crate) fn for_guests(&self, address: WebAddress) -> ForGuests {
        let servers = if self.guests_only_here { Vec::new() } else { SERVERS.map(Into::into).to_vec() };
        ForGuests { address, servers }
    }

    /// Where the models are that the hub runs itself.
    pub(crate) fn models(&self, data: &Path) -> PathBuf {
        self.models.clone().unwrap_or_else(|| data.join("models"))
    }

    pub(crate) fn updates_from(&self) -> anyhow::Result<Source> {
        Ok(self.updates_from.as_deref().unwrap_or(RELEASES).parse()?)
    }

    pub fn data(&self) -> anyhow::Result<PathBuf> {
        match &self.data {
            Some(folder) => std::path::absolute(folder).context("the data folder is not valid"),
            None if hub_service::is_this() => Ok(hub_service::data_folder()?),
            None => Ok(dirs::data_local_dir().context("please set --data")?.join("PrivateHomeHub").join("server")),
        }
    }

    /// Whether somebody wants something else than what a hub does anyway, apart from where its data is.
    pub(crate) fn has_wishes(&self) -> anyhow::Result<bool> {
        let usual = LISTEN == self.listen && APPS_LISTEN == self.apps_listen && WEB_LISTEN == self.web_listen;
        let arguments = Self { data: None, ..self.clone() }.arguments()?;
        Ok(!usual || arguments.is_none_or(|all| all.len() > 3))
    }

    /// What to start a hub with so that it gets the same settings. `None` with a database of its own, because the
    /// password for that should not be written down where every program can read it.
    pub(crate) fn arguments(&self) -> anyhow::Result<Option<Vec<String>>> {
        let Self {
            data,
            listen,
            addresses,
            relays,
            homes_only_here,
            guests_only_here,
            unlisted,
            apps_listen,
            web_listen,
            certificates_from,
            apps_addresses,
            funnel,
            site,
            database_url,
            postgres_programs,
            models,
            no_photo_search,
            no_photo_reading,
            no_transcription,
            no_search_model,
            allow_local_web,
            updates_from,
            kept: _,
            weather_service,
            electricity_service,
            device_register,
            plugin_services,
            logo_service,
            sign_in_service,
            issue_service,
            pretend_web,
            mail_service,
            map,
            any_password_in_browsers: _,
            between_homes: _,
        } = self;
        if database_url.is_some() {
            return Ok(None);
        }
        let mut arguments = vec![
            format!("--listen={listen}"),
            format!("--apps-listen={apps_listen}"),
            format!("--web-listen={web_listen}"),
        ];
        for (name, folder) in [
            ("data", data),
            ("postgres-programs", postgres_programs),
            ("models", models),
            ("funnel", funnel),
            ("site", site),
        ] {
            if let Some(folder) = folder {
                arguments.push(format!("--{name}={}", std::path::absolute(folder)?.display()));
            }
        }
        arguments.extend(addresses.iter().map(|address| format!("--address={address}")));
        arguments.extend(relays.iter().map(|address| format!("--relay={address}")));
        arguments.extend(apps_addresses.iter().map(|address| format!("--apps-address={address}")));
        arguments.extend(certificates_from.iter().map(|address| format!("--certificates-from={address}")));
        if let Some(place) = updates_from {
            arguments.push(match place.parse()? {
                Source::Folder(folder) => format!("--updates-from={}", folder.display()),
                Source::GitHub(_) | Source::Web(_) => format!("--updates-from={place}"),
            });
        }
        arguments.extend(weather_service.iter().map(|address| format!("--weather-service={address}")));
        arguments.extend(electricity_service.iter().map(|address| format!("--electricity-service={address}")));
        arguments.extend(device_register.iter().map(|address| format!("--device-register={address}")));
        arguments.extend(plugin_services.iter().map(|service| format!("--plugin-service={service}")));
        arguments.extend(logo_service.iter().map(|address| format!("--logo-service={address}")));
        arguments.extend(sign_in_service.iter().map(|address| format!("--sign-in-service={address}")));
        arguments.extend(issue_service.iter().map(|address| format!("--issue-service={address}")));
        arguments.extend(pretend_web.iter().map(|port| format!("--pretend-web={port}")));
        arguments.extend(mail_service.iter().map(|servers| format!("--mail-service={servers}")));
        arguments.extend(map.iter().map(|address| format!("--map={address}")));
        let switches = [
            ("unlisted", unlisted),
            ("homes-only-here", homes_only_here),
            ("guests-only-here", guests_only_here),
            ("no-photo-search", no_photo_search),
            ("no-photo-reading", no_photo_reading),
            ("no-transcription", no_transcription),
            ("no-search-model", no_search_model),
            ("allow-local-web", allow_local_web),
        ];
        arguments.extend(switches.iter().filter(|(_, on)| **on).map(|(name, _)| format!("--{name}")));
        Ok(Some(arguments))
    }
}
