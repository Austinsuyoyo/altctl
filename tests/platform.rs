//! What altctl does with a kind of account that it can only show. None of the real ones is of this kind.

use altctl::config::Config;
use altctl::engine::{self, Mode};
use altctl::files::Paths;
use altctl::platform::{About, Credential, Platform, Span, Switching, Usage, encoded};
use altctl::policy::Why;
use altctl::server::{Api, FetchError};
use jiff::Timestamp;
use std::fs;
use std::path::Path;

struct Shown;
static SHOWN: Shown = Shown;

impl Platform for Shown {
    fn key(&self) -> &'static str {
        "shown"
    }

    fn program(&self) -> &'static str {
        "Shown"
    }

    fn switching(&self) -> Option<&dyn Switching> {
        None
    }

    fn live(&self, _home: &Path) -> Result<Option<Credential>, String> {
        Ok(Some(Credential::default()))
    }

    fn about(&self, _credential: &Credential) -> About {
        About { id: Some("me".into()), email: "me@example.com".into(), expires_at: Timestamp::MAX, ..About::default() }
    }

    fn usage(&self, _home: &Path, _api: &Api, _credential: &Credential) -> Result<Usage, FetchError> {
        Ok(Usage { plan: None, spans: vec![Span { minutes: 10_080, used: 64.0, resets_at: None }] })
    }
}

#[test]
fn a_platform_without_switching_is_only_shown() {
    let home = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("platform-{}", std::process::id()));
    let place = Paths::under(&home).at(&SHOWN);
    // What somebody put into its store does not count.
    fs::create_dir_all(&place.store).unwrap();
    fs::write(place.store.join("other.json"), r#"{"login":{}}"#).unwrap();
    let config = Config::parse(include_str!("../config.example.toml")).unwrap();
    let round = engine::round(&place, &config, &Api::new(), Mode::Act).unwrap();
    let ids: Vec<&str> = round.logins.all.iter().map(|l| l.id.as_str()).collect();
    assert_eq!((ids, round.decision.why, round.moved_to), (vec!["me"], Why::ByHand, None));
    let limit = &round.decision.verdicts[0].limits[0];
    assert_eq!((limit.used, limit.cap), (64.0, 100.0));
    assert_eq!(fs::read_dir(&place.store).unwrap().count(), 1, "it keeps a login");
    let refused = |said: Result<(), String>| assert!(said.unwrap_err().contains("only shows the usage of Shown"));
    refused(engine::switch(&place, &Api::new(), "me").map(drop));
    refused(place.sign_in(&[], || ()).map(drop));
    refused(place.remove("other").map(drop));
    assert_eq!(encoded("a.b@c-d"), "a_2eb_40c-d");
    fs::remove_dir_all(home).unwrap();
}
