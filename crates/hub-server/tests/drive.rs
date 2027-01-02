//! Files opened as a network drive by programs that somebody else made.

mod common;

use common::{TestHub, family};
use hub_client::protocol::{
    Audience,
    apps::{Access, Allowed},
};
use jiff::Timestamp;
use reqwest::{Client, Method, Response, StatusCode};

fn allowed(access: Access, private: bool) -> Allowed {
    Allowed { areas: [("files".to_owned(), access)].into(), private }
}

struct Drive {
    http: Client,
    address: String,
    username: String,
    password: String,
}

impl Drive {
    async fn send(&self, method: &str, path: &str, headers: &[(&str, &str)], body: &[u8]) -> Response {
        let method = Method::from_bytes(method.as_bytes()).unwrap();
        let mut request = self.http.request(method, format!("{}/{path}", self.address));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        request.basic_auth(&self.username, Some(&self.password)).body(body.to_vec()).send().await.unwrap()
    }

    async fn put(&self, path: &str, body: &[u8]) -> StatusCode {
        self.send("PUT", path, &[], body).await.status()
    }

    async fn moved(&self, from: &str, to: &str) -> StatusCode {
        let to = format!("{}/{to}", self.address);
        self.send("MOVE", from, &[("destination", &to), ("overwrite", "T")], b"").await.status()
    }

    async fn list(&self, path: &str) -> String {
        let reply = self.send("PROPFIND", path, &[("depth", "1")], b"").await;
        assert_eq!(reply.status(), StatusCode::MULTI_STATUS, "{path}");
        reply.text().await.unwrap()
    }
}

#[tokio::test]
async fn files_as_a_drive() {
    let hub = TestHub::start().await;
    let (emil, anna) = family(&hub).await;
    let connect = async |session: &hub_client::Session, access, private| {
        let app = session.connect_app("Explorer", allowed(access, private)).await.unwrap();
        Drive {
            http: Client::builder().no_proxy().build().unwrap(),
            address: format!("http://{}/files", hub.running.apps_address),
            username: app.username,
            password: app.password,
        }
    };
    let drive = connect(&emil, Access::Write, true).await;
    let annas = connect(&anna, Access::Write, true).await;
    let looking = connect(&anna, Access::Read, false).await;
    let session = &emil;
    let in_app = async |space, parent| session.files(space, parent, 0).await.unwrap();

    // What is put on the drive shows up in the app, and saving again makes no second file.
    assert_eq!(drive.send("MKCOL", "Everyone%20at%20home/House", &[], b"").await.status(), StatusCode::CREATED);
    assert_eq!(drive.put("Everyone%20at%20home/House/rent.txt", b"").await, StatusCode::CREATED);
    assert_eq!(drive.put("Everyone%20at%20home/House/rent.txt", b"900").await, StatusCode::NO_CONTENT);
    assert_eq!(drive.put("Everyone%20at%20home/House/rent.txt", b"950 a month").await, StatusCode::NO_CONTENT);
    let house = &in_app(Audience::Home, None).await[0];
    let rent = &in_app(Audience::Home, Some(house.id)).await[0];
    assert_eq!((rent.name.as_str(), rent.size), ("rent.txt", 11));
    // The empty file was nothing, but 900 may still be of interest to somebody.
    let versions = emil.details(rent.id).await.unwrap().versions;
    assert_eq!(versions.iter().map(|version| version.size).collect::<Vec<_>>(), [3]);

    // Parts can be read, and files written by programs that move the new one over the old one stay the same file.
    let part = looking.send("GET", "Everyone%20at%20home/House/rent.txt", &[("range", "bytes=4-6")], b"").await;
    assert_eq!((part.status(), part.text().await.unwrap().as_str()), (StatusCode::PARTIAL_CONTENT, "a m"));
    drive.put("Everyone%20at%20home/House/rent.tmp", b"1000").await;
    assert!(
        drive.moved("Everyone%20at%20home/House/rent.tmp", "Everyone%20at%20home/House/rent.txt").await.is_success()
    );
    let now = in_app(Audience::Home, Some(house.id)).await;
    assert_eq!((now.len(), now[0].id, now[0].size), (1, rent.id, 4));

    // Two files with one name are both there, and the mark leads to the right one.
    let device = tempfile::tempdir().unwrap();
    let path = device.path().join("rent.txt");
    std::fs::write(&path, "another").unwrap();
    let other = emil.upload(&path, Audience::Home, Some(house.id), |_| ()).await.unwrap();
    let id = other.id.simple().to_string();
    let mark = &id[id.len() - 6..];
    let name = format!("rent%20({mark}).txt");
    assert!(drive.list("Everyone%20at%20home/House/").await.contains(mark));
    let found = drive.send("GET", &format!("Everyone%20at%20home/House/{name}"), &[], b"").await;
    assert_eq!(found.text().await.unwrap(), "another");

    // What is private stays with its person, and apps that may not see it do not learn that it exists.
    drive.put("Private/present.txt", b"a bicycle").await;
    assert!(drive.list("Private/").await.contains("present.txt"));
    assert!(!annas.list("Private/").await.contains("present.txt"));
    assert!(!looking.list("").await.contains("Private"));
    assert_eq!(looking.send("GET", "Private/", &[], b"").await.status(), StatusCode::NOT_FOUND);
    // Without permission nothing changes.
    assert_eq!(looking.put("Everyone%20at%20home/x.txt", b"x").await, StatusCode::FORBIDDEN);
    assert_eq!(looking.send("DELETE", "Everyone%20at%20home/House", &[], b"").await.status(), StatusCode::FORBIDDEN);

    // A lock in a private place is nobody else's business, one in a shared place is everybody's.
    let lock = br#"<lockinfo xmlns="DAV:"><lockscope><exclusive/></lockscope><locktype><write/></locktype></lockinfo>"#;
    for path in ["Private/a.txt", "Everyone%20at%20home/House/rent.txt"] {
        assert!(drive.send("LOCK", path, &[], lock).await.status().is_success());
    }
    assert_eq!(annas.put("Private/a.txt", b"mine").await, StatusCode::CREATED);
    assert_eq!(annas.put("Everyone%20at%20home/House/rent.txt", b"no").await, StatusCode::LOCKED);

    // Notes computers write for themselves work, but nobody has to look at them.
    assert_eq!(drive.put("Everyone%20at%20home/House/.DS_Store", b"view").await, StatusCode::CREATED);
    assert!(drive.list("Everyone%20at%20home/House/").await.contains(".DS_Store"));
    assert_eq!(in_app(Audience::Home, Some(house.id)).await.len(), 2);

    // Photos are sorted by month, and nothing else can be put there.
    let mut photo = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(40, 30).write_to(&mut photo, image::ImageFormat::Png).unwrap();
    let now = Timestamp::now().strftime("%Y-%m").to_string();
    let put = async |path: &str, time: &str| {
        let path = format!("Photos%20(Everyone%20at%20home)/{path}");
        let sent = drive.send("PUT", &path, &[("x-oc-mtime", time)], photo.get_ref()).await;
        assert_eq!(sent.status(), StatusCode::CREATED, "{path}");
    };
    put(&format!("{now}/lake.png"), "1561975200").await;
    assert!(drive.list("Photos%20(Everyone%20at%20home)/").await.contains("2019-07"));
    assert!(drive.list("Photos%20(Everyone%20at%20home)/2019-07/").await.contains("lake.png"));
    assert_eq!(emil.wall().await.unwrap().len(), 1);
    // What somebody puts into another month stays there, on its own day if that is in this month.
    put("2018-05/sea.png", "1526810400").await;
    put("2018-05/hill.png", "1561975200").await;
    let may = drive.list("Photos%20(Everyone%20at%20home)/2018-05/").await;
    assert!(may.contains("sea.png") && may.contains("20 May 2018") && may.contains("hill.png"), "{may}");
    assert_eq!(drive.put("Photos%20(Everyone%20at%20home)/list.txt", b"x").await, StatusCode::FORBIDDEN);

    // A folder with everything in it, copied to where only one person sees it, and deleted into the trash.
    let to = format!("{}/Private/House", drive.address);
    let copied = drive.send("COPY", "Everyone%20at%20home/House", &[("destination", &to)], b"").await;
    assert_eq!(copied.status(), StatusCode::CREATED);
    assert_eq!(drive.send("GET", "Private/House/rent.txt", &[], b"").await.text().await.unwrap(), "1000");
    assert_eq!(drive.send("DELETE", "Private/House", &[], b"").await.status(), StatusCode::NO_CONTENT);
    assert!(emil.trash().await.unwrap().iter().any(|file| file.name == "House"));
}

/// `litmus` checks servers against the standard, and `rclone` is what many people use to keep folders the same.
#[tokio::test]
#[ignore = "needs litmus and rclone"]
async fn programs_of_others_accept_the_drive() {
    let hub = TestHub::start().await;
    let (emil, _) = family(&hub).await;
    let app = emil.connect_app("rclone", allowed(Access::Write, true)).await.unwrap();
    let address = format!("http://{}/files/", hub.running.apps_address);
    let run = async |program: &str, arguments: &[&str]| {
        let output = tokio::process::Command::new(program).args(arguments).output().await.unwrap();
        let text = String::from_utf8_lossy(&[output.stdout, output.stderr].concat()).into_owned();
        println!("{program} {arguments:?}\n{text}");
        (output.status.success(), text)
    };

    let password = run("rclone", &["obscure", &app.password]).await.1;
    let remote = |path: &str| {
        let (user, password) = (&app.username, password.trim());
        format!(":webdav,url='{address}',vendor=owncloud,user='{user}',pass='{password}':{path}")
    };
    let here = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(here.path().join("Taxes/2026 & before")).unwrap();
    for (name, size) in [("Taxes/a.pdf", 10), ("Taxes/2026 & before/æøå #1.txt", 0), ("video.bin", 20_000_000)] {
        std::fs::write(here.path().join(name), vec![7; size]).unwrap();
    }
    let (here, there) = (here.path().to_str().unwrap(), remote("Everyone at home/Backup"));
    assert!(run("rclone", &["sync", here, &there]).await.0);
    assert!(run("rclone", &["check", "--download", here, &there]).await.0);
    let again = run("rclone", &["sync", "-v", here, &there]).await;
    assert!(again.0 && again.1.contains("There was nothing to transfer"));

    let (_, report) =
        run("litmus", &["-k", &format!("{address}Everyone%20at%20home/"), &app.username, &app.password]).await;
    assert!(!report.contains("FAIL"));
}
