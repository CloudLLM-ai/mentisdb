//! Who may still try the dashboard PIN: known devices, and a lifetime budget of
//! wrong guesses for everybody else.
//!
//! The rate limits of [`PinLimiter`] slow guessing down, but a PIN of four
//! digits has only 10,000 values, so a patient attacker with many addresses
//! gets there in days. Two things kept in [`GUARD_FILE`] stop that:
//!
//! - **Known devices.** A browser that signs in gets a long-lived random cookie
//!   ([`DEVICE_COOKIE`]). It does not sign anybody in. It only gives that
//!   browser an allowance of its own, so whatever strangers do, the owner can
//!   still type the PIN there.
//! - **A budget for strangers.** With a PIN shorter than [`STRONG_PIN_CHARS`],
//!   clients without that cookie get [`STRANGER_BUDGET`] wrong guesses in
//!   total, across restarts. Then only known devices may try, until the
//!   operator sets another PIN, or deletes the file, and restarts. Longer PINs
//!   need no such budget, and strangers cannot use it to shut new devices out.
//!
//! The check and its bookkeeping happen under one lock, so requests sent
//! together cannot all be compared before the first failure is counted.

use super::{PinLimiter, PIN_LIMITER};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::Instant;
use uuid::Uuid;

/// Shortest PIN the settings screen accepts. A shorter one that is already
/// configured keeps working.
pub(crate) const MIN_PIN_CHARS: usize = 6;
/// PINs from this length on have no lifetime budget for strangers.
pub(crate) const STRONG_PIN_CHARS: usize = 12;
/// Wrong guesses all unknown clients together get against a shorter PIN: a 1%
/// chance of hitting a random four-digit one.
pub(crate) const STRANGER_BUDGET: u32 = 100;
/// Wrong PINs in a row after which a device is forgotten, in case its cookie
/// was stolen.
pub(crate) const DEVICE_MAX_FAILURES: u32 = 20;
/// Most devices remembered; the one unused for longest makes room.
pub(crate) const MAX_DEVICES: usize = 32;
/// Cookie that marks a browser which has signed in before.
pub(crate) const DEVICE_COOKIE: &str = "mentisdb_device";
/// How long a browser keeps [`DEVICE_COOKIE`]; every login renews it.
pub(crate) const DEVICE_COOKIE_MAX_AGE_SECS: u64 = 365 * 24 * 60 * 60;
/// File in the data directory that holds the state (mode `0600`).
pub(crate) const GUARD_FILE: &str = "dashboard-pin-guard.json";

/// A browser that has signed in. Only the hash of its cookie is kept.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Device {
    token_sha256: String,
    /// Unix seconds of the latest login.
    last_login: i64,
    /// Wrong PINs since the latest correct one.
    failures: u32,
}

/// What [`GUARD_FILE`] holds.
#[derive(Debug, Default, Serialize, Deserialize)]
struct GuardState {
    /// Wrong guesses by unknown clients against a short PIN.
    #[serde(default)]
    stranger_failures: u32,
    #[serde(default)]
    devices: Vec<Device>,
    /// Salted hash of the PIN all of this is about.
    #[serde(default)]
    pin: Option<PinPrint>,
}

/// Tells whether the PIN is still the one the state was kept for.
#[derive(Debug, Serialize, Deserialize)]
struct PinPrint {
    salt: String,
    sha256: String,
}

impl PinPrint {
    fn new(pin: &str) -> Self {
        let salt = Uuid::new_v4().simple().to_string();
        let sha256 = token_hash(&format!("{salt}{pin}"));
        Self { salt, sha256 }
    }

    fn matches(&self, pin: &str) -> bool {
        self.sha256 == token_hash(&format!("{}{pin}", self.salt))
    }
}

/// The answer to one PIN attempt.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PinCheck {
    /// The PIN is right.
    Accepted,
    /// The PIN is wrong; the attempt was counted.
    Wrong,
    /// Not compared: this client, or everybody, must wait this many seconds.
    Wait(u64),
    /// Not compared: strangers have used up [`STRANGER_BUDGET`].
    KnownDevicesOnly,
}

/// State per data directory, read from disk on first use.
static GUARDS: LazyLock<Mutex<HashMap<PathBuf, GuardState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn with_guard<T>(dir: &Path, work: impl FnOnce(&mut GuardState) -> T) -> T {
    let mut guards = GUARDS.lock().unwrap_or_else(|e| e.into_inner());
    let state = guards
        .entry(dir.to_path_buf())
        .or_insert_with(|| GuardState::load(dir));
    work(state)
}

/// Checks `provided` against `required` for the client `ip_key`, which sent
/// `device_token` as its [`DEVICE_COOKIE`], and counts the outcome.
pub(crate) fn check_pin(
    dir: &Path,
    ip_key: &str,
    device_token: Option<&str>,
    provided: &str,
    required: &str,
) -> PinCheck {
    with_guard(dir, |state| {
        state.follow_pin(dir, required);
        let mut limiter = PIN_LIMITER.lock().unwrap_or_else(|e| e.into_inner());
        let attempt = Attempt {
            ip_key,
            device_token,
            provided,
            required,
        };
        state.check(dir, &mut limiter, &attempt, Instant::now())
    })
}

/// Remembers the browser that just signed in and returns the value for its
/// [`DEVICE_COOKIE`]: the one it has when that is known, else a new one.
pub(crate) fn remember_device(dir: &Path, current: Option<&str>) -> String {
    let now = chrono::Utc::now().timestamp();
    with_guard(dir, |state| {
        let token = match current.filter(|token| state.device(token).is_some()) {
            Some(known) => known.to_string(),
            None => format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple()),
        };
        state.remember(&token, now);
        state.save(dir);
        token
    })
}

/// The value of [`DEVICE_COOKIE`] in a `Cookie` header.
pub(crate) fn device_token(cookies: &str) -> Option<&str> {
    cookies.split(';').find_map(|part| {
        let (name, value) = part.trim().split_once('=')?;
        (name == DEVICE_COOKIE).then_some(value)
    })
}

struct Attempt<'a> {
    ip_key: &'a str,
    device_token: Option<&'a str>,
    provided: &'a str,
    required: &'a str,
}

fn token_hash(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

impl GuardState {
    fn load(dir: &Path) -> Self {
        let path = dir.join(GUARD_FILE);
        match std::fs::read(&path) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).unwrap_or_else(|error| Self::unknown(&path, &error))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Self::default(),
            Err(error) => Self::unknown(&path, &error),
        }
    }

    /// Without the count, assume the worst: a damaged file must not hand
    /// strangers a new budget.
    fn unknown(path: &Path, error: &dyn std::fmt::Display) -> Self {
        log::warn!(target: "mentisdb::dashboard", "cannot read {}: {error}. A PIN under {STRONG_PIN_CHARS} characters is refused until the file is deleted and the daemon restarted", path.display());
        Self {
            stranger_failures: STRANGER_BUDGET,
            ..Self::default()
        }
    }

    /// Starts over when the PIN has changed: who knew the old one is a
    /// stranger again, and guesses at the old one say nothing about the new.
    fn follow_pin(&mut self, dir: &Path, required: &str) {
        match &self.pin {
            Some(print) if print.matches(required) => return,
            Some(_) => {
                self.devices.clear();
                self.stranger_failures = 0;
            }
            None => {}
        }
        self.pin = Some(PinPrint::new(required));
        self.save(dir);
    }

    /// Writes the state. A failure is logged: the limits still hold in memory.
    fn save(&self, dir: &Path) {
        if let Err(error) = self.write(dir) {
            log::warn!(target: "mentisdb::dashboard", "cannot save {GUARD_FILE}: {error}");
        }
    }

    fn write(&self, dir: &Path) -> io::Result<()> {
        let temporary = dir.join(format!("{GUARD_FILE}.tmp"));
        let _ = std::fs::remove_file(&temporary);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&temporary)?;
        file.write_all(&serde_json::to_vec(self)?)?;
        // Else a crash can leave an empty file behind the rename.
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temporary, dir.join(GUARD_FILE))
    }

    fn device(&self, token: &str) -> Option<usize> {
        let hash = token_hash(token);
        self.devices.iter().position(|d| d.token_sha256 == hash)
    }

    fn remember(&mut self, token: &str, now: i64) {
        if let Some(known) = self.device(token) {
            self.devices[known].last_login = now;
            self.devices[known].failures = 0;
            return;
        }
        if self.devices.len() >= MAX_DEVICES {
            if let Some(oldest) =
                (0..self.devices.len()).min_by_key(|&i| self.devices[i].last_login)
            {
                self.devices.remove(oldest);
            }
        }
        self.devices.push(Device {
            token_sha256: token_hash(token),
            last_login: now,
            failures: 0,
        });
    }

    fn check(
        &mut self,
        dir: &Path,
        limiter: &mut PinLimiter,
        attempt: &Attempt<'_>,
        now: Instant,
    ) -> PinCheck {
        let device = attempt.device_token.and_then(|token| self.device(token));
        let right = || -> bool {
            subtle::ConstantTimeEq::ct_eq(attempt.provided.as_bytes(), attempt.required.as_bytes())
                .into()
        };

        if let Some(index) = device {
            let key = format!("device:{}", self.devices[index].token_sha256);
            if let Some(wait) = limiter.client_blocked(&key, now) {
                return PinCheck::Wait(wait);
            }
            if right() {
                limiter.record_success(&key);
                if self.devices[index].failures > 0 {
                    self.devices[index].failures = 0;
                    self.save(dir);
                }
                return PinCheck::Accepted;
            }
            limiter.record_client_failure(&key, now);
            self.devices[index].failures += 1;
            log::warn!(target: "mentisdb::dashboard", "wrong dashboard PIN from {} (known device)", attempt.ip_key);
            if self.devices[index].failures >= DEVICE_MAX_FAILURES {
                self.devices.remove(index);
                log::warn!(target: "mentisdb::dashboard", "forgot a known device after {DEVICE_MAX_FAILURES} wrong PINs in a row");
            }
            self.save(dir);
            return PinCheck::Wrong;
        }

        if let Some(wait) = limiter.blocked(attempt.ip_key, now) {
            return PinCheck::Wait(wait);
        }
        let short = attempt.required.chars().count() < STRONG_PIN_CHARS;
        if short && self.stranger_failures >= STRANGER_BUDGET {
            return PinCheck::KnownDevicesOnly;
        }
        if right() {
            // Typing errors of whoever then got it right do not use up the budget.
            let typos = limiter.failures(attempt.ip_key).min(self.stranger_failures);
            limiter.record_success(attempt.ip_key);
            if typos > 0 {
                self.stranger_failures -= typos;
                self.save(dir);
            }
            return PinCheck::Accepted;
        }
        limiter.record_failure(attempt.ip_key, now);
        log::warn!(target: "mentisdb::dashboard", "wrong dashboard PIN from {}", attempt.ip_key);
        if short {
            self.stranger_failures += 1;
            if self.stranger_failures == STRANGER_BUDGET {
                log::warn!(target: "mentisdb::dashboard", "{STRANGER_BUDGET} wrong dashboard PINs: only browsers that have signed in before may try now. Set a PIN of at least {STRONG_PIN_CHARS} characters, or delete {GUARD_FILE}, and restart");
            }
            self.save(dir);
        }
        PinCheck::Wrong
    }
}
