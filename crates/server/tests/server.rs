//! Real clients against a real server, over real TLS connections.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Form, Json, Router,
    extract::Path,
    http::{HeaderMap, StatusCode},
    routing::{get, post},
};
use juicebox_net::{Api, ConnEvent, Connection, Upload};
use juicebox_proto::{
    discord::{self, DiscordBody},
    *,
};
use juicebox_server::{Server, config::Config};
use serde_json::{Value, json};
use tokio::sync::mpsc;

const WAIT: Duration = Duration::from_secs(10);

struct Host {
    dir: tempfile::TempDir,
    server: Server,
}

impl Host {
    async fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(Self::config(&dir, 0)).await.unwrap();
        Self { dir, server }
    }

    async fn start_with(discord: &Discord) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let config = Config {
            discord_client_id: APPLICATION.into(),
            discord_api: format!("{}/api", discord.base),
            discord_cdn: format!("{}/cdn", discord.base),
            ..Self::config(&dir, 0)
        };
        Self { server: Server::start(config).await.unwrap(), dir }
    }

    fn config(dir: &tempfile::TempDir, port: u16) -> Config {
        Config { port, data_dir: dir.path().into(), max_upload_mb: 1, ..Config::default() }
    }

    fn link(&self, invite: &str) -> JoinLink {
        JoinLink {
            host: "127.0.0.1".into(),
            port: self.server.port,
            invite: invite.into(),
            fingerprint: self.server.fingerprint,
        }
    }

    fn api(&self) -> Api {
        Api::new(&self.link("")).unwrap()
    }

    async fn join(&self, invite: &str, name: &str) -> Client {
        let body = RegisterBody {
            invite: invite.into(),
            username: name.into(),
            password: "password123".into(),
            name: String::new(),
        };
        let session = self.api().register(&body).await.unwrap();
        Client::connect(self.api(), session).await
    }

    async fn owner(&self) -> Client {
        let link = self.server.owner_link().await.unwrap().unwrap();
        self.join(&link.invite, "owner").await
    }

    /// The owner plus one regular member.
    async fn pair(&self) -> (Client, Client) {
        let mut owner = self.owner().await;
        let invite = owner.ok(json!({"op": "create_invite"})).await["code"].as_str().unwrap().to_owned();
        let member = self.join(&invite, "member").await;
        (owner, member)
    }
}

struct Client {
    api: Api,
    token: String,
    me: UserId,
    connection: Connection,
    events: mpsc::UnboundedReceiver<ConnEvent>,
    next_id: u32,
    ready: Value,
}

impl Client {
    async fn connect(api: Api, session: Session) -> Self {
        let (tx, events) = mpsc::unbounded_channel();
        let connection = api.connect(session.token.clone(), move |event| drop(tx.send(event)));
        let mut client = Self {
            api,
            token: session.token,
            me: session.user,
            connection,
            events,
            next_id: 0,
            ready: Value::Null,
        };
        client.wait_ready().await;
        client
    }

    async fn next(&mut self) -> ConnEvent {
        tokio::time::timeout(WAIT, self.events.recv())
            .await
            .expect("timed out waiting")
            .expect("connection ended")
    }

    async fn wait_ready(&mut self) {
        self.ready = self.event("ready").await;
    }

    /// The next event with this name, skipping everything else.
    async fn event(&mut self, name: &str) -> Value {
        loop {
            if let ConnEvent::Text(text) = self.next().await {
                let value: Value = serde_json::from_str(&text).unwrap();
                if value["ev"] == name {
                    return value;
                }
            }
        }
    }

    async fn request(&mut self, mut body: Value) -> Result<Value, ApiError> {
        self.next_id += 1;
        body["id"] = self.next_id.into();
        self.connection.send(body.to_string());
        loop {
            if let ConnEvent::Text(text) = self.next().await
                && let Ok(reply) = serde_json::from_str::<Reply>(&text)
                && reply.re == self.next_id
            {
                return reply.err.map_or(Ok(reply.ok.unwrap_or_default()), Err);
            }
        }
    }

    async fn ok(&mut self, body: Value) -> Value {
        self.request(body.clone()).await.unwrap_or_else(|e| panic!("{body} failed: {e}"))
    }

    async fn code(&mut self, body: Value) -> ErrorCode {
        self.request(body.clone()).await.expect_err(&format!("{body} should fail")).code
    }

    async fn say(&mut self, channel: i64, text: &str) -> Value {
        self.ok(json!({"op": "send", "channel": channel, "nonce": text, "body": text})).await
    }

    /// Everything received up to the reply of a harmless request.
    async fn seen_so_far(&mut self) -> Vec<Value> {
        self.next_id += 1;
        self.connection
            .send(json!({"id": self.next_id, "op": "history", "channel": 1, "limit": 1}).to_string());
        let mut seen = vec![];
        loop {
            if let ConnEvent::Text(text) = self.next().await {
                let value: Value = serde_json::from_str(&text).unwrap();
                if value["re"] == self.next_id {
                    return seen;
                }
                seen.push(value);
            }
        }
    }

    async fn upload(&self, name: &str, bytes: Vec<u8>) -> Result<Attachment, ApiError> {
        let upload = Upload {
            name: name.into(),
            mime: "image/png".into(),
            size: bytes.len() as u64,
            dimensions: Some((4, 3)),
            body: bytes,
        };
        self.api.upload(&self.token, upload).await
    }

    async fn status_of(&self, file: &str) -> u16 {
        self.api.download(&self.token, file, None).await.unwrap().status().as_u16()
    }
}

const APPLICATION: &str = "139444103933014847";
/// A Discord server, as Discord uses the word.
const COMMUNITY: &str = "300000000000000001";

/// Stands in for Discord and is just as strict: codes work once, only for the application and
/// address they were made for, and only with the right verifier.
#[derive(Clone)]
struct Discord {
    base: String,
    codes: Arc<Mutex<HashMap<String, (String, &'static str)>>>,
}

const PICTURE: &[u8] = b"\x89PNG\r\n\x1a\n(not really)";

impl Discord {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let discord = Self { base, codes: Arc::default() };
        let codes = discord.codes.clone();
        let token = move |Form(form): Form<HashMap<String, String>>| async move {
            let refuse = |error: &str| (StatusCode::BAD_REQUEST, Json(json!({ "error": error })));
            if form["client_id"] != APPLICATION || form["grant_type"] != "authorization_code" {
                return refuse("invalid_client");
            }
            let Some((challenge, account)) = codes.lock().unwrap().remove(&form["code"]) else {
                return refuse("invalid_grant");
            };
            if form["redirect_uri"] != "http://127.0.0.1:47613/callback"
                || discord::challenge(&form["code_verifier"]) != challenge
            {
                return refuse("invalid_grant");
            }
            (StatusCode::OK, Json(json!({ "access_token": account, "token_type": "Bearer" })))
        };
        let me = |headers: HeaderMap| async move {
            let account =
                headers["authorization"].to_str().unwrap().strip_prefix("Bearer ").unwrap().to_owned();
            let id = 200_000_000_000_000_000u64 + account.len() as u64;
            Json(json!({
                "id": id.to_string(), "username": account, "global_name": format!("{account} Ågren 🍊"),
                "avatar": (account == "alice").then_some("a_0123abcd"),
            }))
        };
        // Only alice and bob are on this Discord server.
        let member = |Path(server): Path<String>, headers: HeaderMap| async move {
            let on_it = matches!(headers["authorization"].to_str().unwrap(), "Bearer alice" | "Bearer bob");
            if server == COMMUNITY && on_it {
                (StatusCode::OK, Json(json!({ "nick": null, "roles": [] })))
            } else {
                (StatusCode::NOT_FOUND, Json(json!({ "message": "Unknown Guild", "code": 10004 })))
            }
        };
        let router = Router::new()
            .route("/api/users/@me/guilds/{server}/member", get(member))
            .route("/api/oauth2/token", post(token))
            .route("/api/users/@me", get(me))
            .route("/cdn/avatars/{id}/{file}", get(|| async { PICTURE }));
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        discord
    }

    /// What the browser brings back after `account` approved a sign-in with this challenge.
    fn approve(&self, account: &'static str, challenge: String) -> String {
        let code = format!("code-{}", self.codes.lock().unwrap().len() + rand::random::<u32>() as usize);
        self.codes.lock().unwrap().insert(code.clone(), (challenge, account));
        code
    }

    /// Everything the app does for one press of the button.
    fn sign_in(&self, host: &Host, account: &'static str, invite: &str) -> DiscordBody {
        let seed = format!("seed for {account}");
        let verifier = discord::verifier(&seed, &host.server.fingerprint);
        DiscordBody {
            code: self.approve(account, discord::challenge(&verifier)),
            seed,
            invite: invite.into(),
        }
    }
}

#[tokio::test]
async fn discord_replaces_passwords_completely() {
    let discord = Discord::start().await;
    let host = Host::start_with(&discord).await;
    let api = host.api();
    assert_eq!(api.info().await.unwrap().discord.as_deref(), Some(APPLICATION));

    // The first link makes an owner, whose name and picture come from Discord.
    let link = host.server.owner_link().await.unwrap().unwrap();
    let session = api.discord(&discord.sign_in(&host, "alice", &link.invite)).await.unwrap();
    assert_eq!(session.username, "alice");
    let mut alice = Client::connect(host.api(), session.clone()).await;
    assert_eq!(alice.ready["discord"], true);
    let mut me = alice.ready["users"][0].clone();
    assert_eq!((me["role"].as_str(), me["name"].as_str()), (Some("owner"), Some("alice Ågren 🍊")));
    if me["avatar"].is_null() {
        me = alice.event("user").await["user"].clone();
    }
    let picture = api.download(&alice.token, me["avatar"].as_str().unwrap(), None).await.unwrap();
    assert_eq!(picture.bytes().await.unwrap(), PICTURE);

    // A second PC needs no invite and gets the same account.
    let again = api.discord(&discord.sign_in(&host, "alice", "")).await.unwrap();
    assert_eq!(again.user, session.user);

    let register = RegisterBody {
        invite: "x".into(),
        username: "mallory".into(),
        password: "password123".into(),
        name: String::new(),
    };
    assert_eq!(api.register(&register).await.unwrap_err().code, ErrorCode::Forbidden);
    let login = LoginBody { username: "alice".into(), password: String::new() };
    assert_eq!(api.login(&login).await.unwrap_err().code, ErrorCode::Forbidden);
    let change = json!({"op": "change_password", "old": "", "new": "password123"});
    assert_eq!(alice.code(change).await, ErrorCode::BadRequest);
}

#[tokio::test]
async fn a_discord_account_alone_opens_nothing() {
    let discord = Discord::start().await;
    let host = Host::start_with(&discord).await;
    let api = host.api();
    let link = host.server.owner_link().await.unwrap().unwrap();
    let session = api.discord(&discord.sign_in(&host, "alice", &link.invite)).await.unwrap();
    let mut alice = Client::connect(host.api(), session).await;

    for invite in ["", "wrong", &link.invite] {
        let error = api.discord(&discord.sign_in(&host, "bob", invite)).await.unwrap_err();
        assert_eq!(error.code, ErrorCode::Forbidden, "with invite {invite:?}");
    }
    let invite = alice.ok(json!({"op": "create_invite"})).await["code"].as_str().unwrap().to_owned();
    // Members don't use up invites by signing in with a link that has one.
    api.discord(&discord.sign_in(&host, "alice", &invite)).await.unwrap();
    let bob = api.discord(&discord.sign_in(&host, "bob", &invite)).await.unwrap();
    let error = api.discord(&discord.sign_in(&host, "charlie", &invite)).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::Forbidden, "invites work once");

    // Whoever is removed stays out until they are invited again, and then gets their account back.
    alice.ok(json!({"op": "remove_member", "user": bob.user})).await;
    let error = api.discord(&discord.sign_in(&host, "bob", "")).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::Forbidden);
    let invite = alice.ok(json!({"op": "create_invite"})).await["code"].as_str().unwrap().to_owned();
    let back = api.discord(&discord.sign_in(&host, "bob", &invite)).await.unwrap();
    assert_eq!(back.user, bob.user);
}

#[tokio::test]
async fn updates_are_for_members_only_and_appear_without_a_restart() {
    let host = Host::start().await;
    let api = host.api();
    let token = host.owner().await.token;
    assert_eq!(api.update(&token).await.unwrap(), None, "nothing published yet");

    let dir = host.dir.path().join("update");
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("app-2.0.0.exe"), b"installer").unwrap();
    let publish = |file: &str| {
        let json = json!({ "version": "2.0.0", "signature": "signed", "file": file });
        std::fs::write(dir.join("update.json"), json.to_string()).unwrap();
    };
    publish("app-2.0.0.exe");
    let update = AppUpdate { version: "2.0.0".into(), signature: "signed".into() };
    assert_eq!(api.update(&token).await.unwrap(), Some(update));
    assert_eq!(api.update_file(&token, 100).await.unwrap(), b"installer");
    assert!(api.update_file(&token, 5).await.is_err(), "larger than allowed");

    assert_eq!(api.update("wrong").await.unwrap_err().code, ErrorCode::Unauthorized);
    assert_eq!(api.update_file("wrong", 100).await.unwrap_err().code, ErrorCode::Unauthorized);
    // Nothing outside the folder can be named, not even by mistake.
    for file in ["../key.pem", "..", "sub/app.exe", "C:app.exe"] {
        publish(file);
        assert_eq!(api.update(&token).await.unwrap(), None, "{file}");
        assert!(api.update_file(&token, 1000).await.is_err(), "{file}");
    }
}

#[tokio::test]
async fn members_of_the_discord_server_get_in_without_an_invite() {
    let discord = Discord::start().await;
    let dir = tempfile::tempdir().unwrap();
    let config = Config {
        discord_client_id: APPLICATION.into(),
        discord_server_id: COMMUNITY.into(),
        // The account that the stand-in gives to "charlie", who isn't on the Discord server.
        discord_owner_id: "200000000000000007".into(),
        discord_api: format!("{}/api", discord.base),
        discord_cdn: format!("{}/cdn", discord.base),
        ..Host::config(&dir, 0)
    };
    let host = Host { server: Server::start(config.clone()).await.unwrap(), dir };
    let api = host.api();
    assert!(api.info().await.unwrap().discord_members);
    assert!(host.server.owner_link().await.unwrap().is_none(), "the owner is already known");

    // Whoever comes first doesn't become the owner.
    let bob = api.discord(&discord.sign_in(&host, "bob", "")).await.unwrap();
    let owner = api.discord(&discord.sign_in(&host, "charlie", "")).await.unwrap();
    let mut owner = Client::connect(host.api(), owner).await;
    let roles: Vec<_> = owner.ready["users"].as_array().unwrap().iter().map(|u| u["role"].clone()).collect();
    assert_eq!(roles, ["member", "owner"]);

    let error = api.discord(&discord.sign_in(&host, "stranger", "")).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::Forbidden);
    let invite = owner.ok(json!({"op": "create_invite"})).await["code"].as_str().unwrap().to_owned();
    api.discord(&discord.sign_in(&host, "stranger", &invite)).await.unwrap();

    // Being on the Discord server doesn't undo being removed. An invite does.
    owner.ok(json!({"op": "remove_member", "user": bob.user})).await;
    let error = api.discord(&discord.sign_in(&host, "bob", "")).await.unwrap_err();
    assert!(error.msg.contains("removed"), "{error}");
    let invite = owner.ok(json!({"op": "create_invite"})).await["code"].as_str().unwrap().to_owned();
    assert_eq!(api.discord(&discord.sign_in(&host, "bob", &invite)).await.unwrap().user, bob.user);

    let nobody = Config { discord_owner_id: String::new(), ..config };
    assert!(Server::start(nobody).await.is_err(), "nobody would be in charge");
}

#[tokio::test]
async fn discord_codes_cannot_be_reused_or_carried_to_another_server() {
    let discord = Discord::start().await;
    let host = Host::start_with(&discord).await;
    let other = Host::start_with(&discord).await;
    let link = host.server.owner_link().await.unwrap().unwrap();
    let used = discord.sign_in(&host, "alice", &link.invite);
    host.api().discord(&used).await.unwrap();
    assert_eq!(host.api().discord(&used).await.unwrap_err().code, ErrorCode::Unauthorized, "a second time");

    // Alice signs in to `other`, whose owner passes everything on to `host`, where she is the owner.
    let stolen = discord.sign_in(&other, "alice", "");
    assert_eq!(host.api().discord(&stolen).await.unwrap_err().code, ErrorCode::Unauthorized);

    let mut guessed = discord.sign_in(&host, "alice", "");
    guessed.seed = "wrong".into();
    assert_eq!(host.api().discord(&guessed).await.unwrap_err().code, ErrorCode::Unauthorized);
}

#[tokio::test]
async fn discord_being_down_or_off_is_explained() {
    let discord = Discord { base: "http://127.0.0.1:9".into(), codes: Arc::default() };
    let host = Host::start_with(&discord).await;
    let error = host.api().discord(&discord.sign_in(&host, "alice", "x")).await.unwrap_err();
    assert!(error.msg.contains("can't reach Discord"), "{error}");

    let host = Host::start().await;
    assert_eq!(host.api().info().await.unwrap().discord, None);
    let error = host.api().discord(&discord.sign_in(&host, "alice", "x")).await.unwrap_err();
    assert_eq!(error.code, ErrorCode::BadRequest);
    let config = Config { discord_client_id: "not a number".into(), ..Host::config(&host.dir, 0) };
    assert!(Server::start(config).await.is_err());
}

#[tokio::test]
async fn two_people_can_talk() {
    let host = Host::start().await;
    let (mut owner, mut member) = host.pair().await;
    assert_eq!(owner.ready["users"][0]["role"], "owner");
    assert_eq!(member.ready["users"].as_array().unwrap().len(), 2);
    assert!(host.server.owner_link().await.unwrap().is_none(), "ownership can only be claimed once");

    let sent = owner.say(1, "hello there").await;
    let got = member.event("message").await;
    assert_eq!(got["message"]["body"], "hello there");
    assert_eq!(got["message"]["id"], sent["id"]);

    member.ok(json!({"op": "react", "message": sent["id"], "emoji": "👍", "on": true})).await;
    let updated = owner.event("message_updated").await;
    assert_eq!(updated["message"]["reactions"][0]["users"][0], member.me);

    owner.ok(json!({"op": "edit", "message": sent["id"], "body": "hello again"})).await;
    assert_eq!(member.event("message_updated").await["message"]["reactions"][0]["emoji"], "👍");
    let history = member.ok(json!({"op": "history", "channel": 1})).await;
    assert_eq!(history[0]["body"], "hello again");
    assert!(history[0]["edited_at"].is_number());
}

#[tokio::test]
async fn an_impostor_server_is_refused() {
    let host = Host::start().await;
    let mut link = host.link("");
    link.fingerprint[0] ^= 1;
    let error = Api::new(&link).unwrap().info().await.unwrap_err();
    assert_eq!(error.code, ErrorCode::Forbidden, "{error}");
    assert_eq!(host.api().info().await.unwrap().protocol, PROTOCOL);
}

#[tokio::test]
async fn members_cannot_use_admin_powers() {
    let host = Host::start().await;
    let (mut owner, mut member) = host.pair().await;
    let theirs = owner.say(1, "mine").await["id"].clone();
    for request in [
        json!({"op": "create_channel", "name": "x", "kind": "text"}),
        json!({"op": "delete_channel", "channel": 1}),
        json!({"op": "create_invite"}),
        json!({"op": "list_invites"}),
        json!({"op": "remove_member", "user": owner.me}),
        json!({"op": "reset_password", "user": owner.me}),
        json!({"op": "set_role", "user": member.me, "role": "admin"}),
        json!({"op": "rename_server", "name": "x"}),
        json!({"op": "delete", "message": theirs}),
        json!({"op": "edit", "message": theirs, "body": "x"}),
    ] {
        assert_eq!(member.code(request.clone()).await, ErrorCode::Forbidden, "{request}");
    }
    // Admins still can't touch the owner.
    owner.ok(json!({"op": "set_role", "user": member.me, "role": "admin"})).await;
    member.ok(json!({"op": "create_channel", "name": "plans", "kind": "text"})).await;
    assert_eq!(member.code(json!({"op": "remove_member", "user": owner.me})).await, ErrorCode::Forbidden);
    assert_eq!(member.code(json!({"op": "reset_password", "user": owner.me})).await, ErrorCode::Forbidden);
}

#[tokio::test]
async fn dms_and_their_files_stay_private() {
    let host = Host::start().await;
    let (mut owner, mut member) = host.pair().await;
    let invite = owner.ok(json!({"op": "create_invite"})).await["code"].as_str().unwrap().to_owned();
    let mut outsider = host.join(&invite, "outsider").await;

    let dm = owner.ok(json!({"op": "open_dm", "user": member.me})).await["id"].clone();
    let file = owner.upload("secret.png", vec![1, 2, 3]).await.unwrap().id;
    assert_eq!((owner.status_of(&file).await, member.status_of(&file).await), (200, 404));
    owner.ok(json!({"op": "send", "channel": dm, "nonce": "s", "body": "psst", "attachments": [file]})).await;

    assert_eq!(member.event("message").await["message"]["attachments"][0]["name"], "secret.png");
    assert_eq!((member.status_of(&file).await, outsider.status_of(&file).await), (200, 404));
    for request in [
        json!({"op": "history", "channel": dm}),
        json!({"op": "send", "channel": dm, "nonce": "x", "body": "hi"}),
        json!({"op": "typing", "channel": dm}),
    ] {
        assert_eq!(outsider.code(request).await, ErrorCode::NotFound);
    }
    let leaked = outsider.seen_so_far().await;
    assert!(!leaked.iter().any(|e| matches!(e["ev"].as_str(), Some("message" | "channel"))), "{leaked:?}");
}

#[tokio::test]
async fn files_round_trip_with_ranges_and_limits() {
    let host = Host::start().await;
    let mut owner = host.owner().await;
    let bytes: Vec<u8> = (0..700_000u32).map(|i| (i % 251) as u8).collect();
    let info = owner.upload("C:\\pics\\naïve cat.png", bytes.clone()).await.unwrap();
    assert_eq!((info.name.as_str(), info.size, info.width), ("naïve cat.png", 700_000, Some(4)));

    let whole = owner.api.download(&owner.token, &info.id, None).await.unwrap();
    assert_eq!(whole.headers()["x-content-type-options"], "nosniff");
    assert_eq!(whole.bytes().await.unwrap(), bytes);
    let part = owner.api.download(&owner.token, &info.id, Some("bytes=500000-500099")).await.unwrap();
    assert_eq!(part.status(), 206);
    assert_eq!(part.headers()["content-range"], "bytes 500000-500099/700000");
    assert_eq!(part.bytes().await.unwrap(), bytes[500_000..500_100]);

    assert_eq!(owner.upload("big.png", vec![0; (1 << 20) + 1]).await.unwrap_err().code, ErrorCode::TooLarge);
    assert_eq!(owner.upload("none.png", vec![]).await.unwrap_err().code, ErrorCode::BadRequest);
    assert!(owner.api.download("wrong", &info.id, None).await.unwrap().status() == 401);

    // Deleting the message deletes the file from disk as well.
    let sent = owner
        .ok(json!({"op": "send", "channel": 1, "nonce": "f", "body": "", "attachments": [info.id]}))
        .await;
    let on_disk = || std::fs::read_dir(host.dir.path().join("files")).unwrap().count();
    assert_eq!(on_disk(), 1, "failed uploads leave nothing behind");
    owner.ok(json!({"op": "delete", "message": sent["id"]})).await;
    assert_eq!((owner.status_of(&info.id).await, on_disk()), (404, 0));
}

#[tokio::test]
async fn slow_uploads_are_not_cut_off() {
    let host = Host::start().await;
    let owner = host.owner().await;
    let api = Api::with_read_timeout(&host.link(""), Duration::from_millis(300)).unwrap();
    let chunks = futures_util::stream::unfold(0, |n| async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        (n < 10).then(|| (Ok::<_, std::io::Error>(vec![n; 1000]), n + 1))
    });
    let upload = Upload {
        name: "slow.bin".into(),
        mime: "application/octet-stream".into(),
        size: 10_000,
        dimensions: None,
        body: reqwest::Body::wrap_stream(chunks),
    };
    let started = std::time::Instant::now();
    assert_eq!(api.upload(&owner.token, upload).await.unwrap().size, 10_000);
    assert!(started.elapsed() > Duration::from_millis(900), "the upload has to outlast the timeout");
}

#[tokio::test]
async fn clients_recover_from_a_server_restart_without_losing_or_repeating_messages() {
    let Host { dir, server } = Host::start().await;
    let host = Host { dir, server };
    let mut owner = host.owner().await;
    owner.say(1, "before").await;

    let Host { dir, server } = host;
    let port = server.port;
    let fingerprint = server.fingerprint;
    server.shutdown().await;
    while !matches!(owner.next().await, ConnEvent::Lost { .. }) {}

    let server = Server::start(Host::config(&dir, port)).await.unwrap();
    assert_eq!(server.fingerprint, fingerprint);
    owner.connection.retry_now();
    owner.wait_ready().await;

    // As if the reply to "before" had been lost: the client sends the same message again.
    owner.say(1, "before").await;
    owner.say(1, "after").await;
    let history = owner.ok(json!({"op": "history", "channel": 1})).await;
    let bodies: Vec<_> = history.as_array().unwrap().iter().map(|m| m["body"].as_str().unwrap()).collect();
    assert_eq!(bodies, ["before", "after"]);
    server.shutdown().await;
}

#[tokio::test]
async fn removed_members_are_signed_out_at_once() {
    let host = Host::start().await;
    let (mut owner, mut member) = host.pair().await;
    owner.ok(json!({"op": "remove_member", "user": member.me})).await;
    member.connection.retry_now();
    loop {
        match member.next().await {
            ConnEvent::SignedOut => break,
            ConnEvent::Lost { .. } => member.connection.retry_now(),
            _ => {}
        }
    }
    let login = LoginBody { username: "member".into(), password: "password123".into() };
    assert_eq!(host.api().login(&login).await.unwrap_err().code, ErrorCode::Unauthorized);
}

#[tokio::test]
async fn password_changes_sign_out_other_devices_only() {
    let host = Host::start().await;
    let mut desktop = host.owner().await;
    let login = |password: &str| LoginBody { username: "OWNER".into(), password: password.into() };
    let session = host.api().login(&login("password123")).await.unwrap();
    let mut laptop = Client::connect(host.api(), session).await;

    let change = |old: &str| json!({"op": "change_password", "old": old, "new": "correct horse"});
    assert_eq!(desktop.code(change("nope")).await, ErrorCode::Forbidden);
    desktop.ok(change("password123")).await;
    desktop.say(1, "still here").await;
    while laptop.next().await != ConnEvent::SignedOut {
        laptop.connection.retry_now();
    }
    assert!(host.api().login(&login("password123")).await.is_err());
    assert!(host.api().login(&login("correct horse")).await.is_ok());
}

#[tokio::test]
async fn guessing_passwords_is_rate_limited() {
    let host = Host::start().await;
    host.owner().await;
    let api = host.api();
    let guess = LoginBody { username: "owner".into(), password: "guess".into() };
    let mut codes = vec![];
    for _ in 0..12 {
        codes.push(api.login(&guess).await.unwrap_err().code);
    }
    assert_eq!(codes[0], ErrorCode::Unauthorized);
    assert_eq!(codes[11], ErrorCode::RateLimited);
}

#[tokio::test]
async fn nonsense_gets_an_answer_instead_of_a_disconnect() {
    let host = Host::start().await;
    let mut owner = host.owner().await;
    owner.connection.send("not json".into());
    owner.connection.send("{}".into());
    assert_eq!(owner.code(json!({"op": "from_the_future"})).await, ErrorCode::BadRequest);
    assert_eq!(
        owner.code(json!({"op": "voice_flags", "muted": true, "deafened": false})).await,
        ErrorCode::NotFound
    );
    let channels = owner.ready["channels"].as_array().unwrap();
    let voice = channels.iter().find(|c| c["kind"] == "voice").unwrap()["id"].clone();
    let layout = json!({"mic": "0", "screen": "1", "screen_audio": "2", "mics": [], "screens": [], "screen_audios": []});
    let join = json!({"op": "voice_join", "channel": voice, "sdp": "garbage", "host": "127.0.0.1", "layout": layout});
    assert_eq!(owner.code(join).await, ErrorCode::BadRequest);
    // The failed join must not leave a ghost in the channel.
    let last_voice = owner.seen_so_far().await.into_iter().rfind(|e| e["ev"] == "voice");
    assert!(last_voice.is_none_or(|e| e["members"] == json!([])));
    owner.say(1, "still connected").await;
}
