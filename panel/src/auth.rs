use crate::{ApiError, denied, internal, invalid};
use anyhow::{Result, ensure};
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use axum::http::StatusCode;
use rand::{RngCore, rngs::OsRng};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

pub const PASSWORD: &str = "/var/lib/hy2-panel/password";
pub const LIFETIME: u64 = 8 * 3600;

pub fn save(path: &Path, password: &str) -> Result<()> {
    ensure!(
        (12..=128).contains(&password.len()),
        "密码长度须为 12–128 字节"
    );
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(password.as_bytes(), &salt)?
        .to_string();
    let mut tmp = NamedTempFile::new_in(path.parent().unwrap())?;
    tmp.write_all(hash.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}

#[derive(Default)]
struct Attempts(Vec<(IpAddr, Instant)>);

impl Attempts {
    fn record(&mut self, ip: IpAddr, now: Instant) -> Result<(), ApiError> {
        self.0
            .retain(|(_, at)| now.duration_since(*at) < Duration::from_secs(60));
        if self.0.len() >= 30 || self.0.iter().filter(|(addr, _)| *addr == ip).count() >= 5 {
            return Err(ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "尝试过于频繁，请稍后再试",
            ));
        }
        self.0.push((ip, now));
        Ok(())
    }
}

pub struct Auth {
    path: PathBuf,
    // Serialize expensive Argon2 operations, including rotation, on small VPSes.
    attempts: tokio::sync::Mutex<Attempts>,
    sessions: Mutex<HashMap<String, Instant>>,
}

impl Auth {
    pub fn new(path: PathBuf) -> Result<Self> {
        PasswordHash::new(&fs::read_to_string(&path)?)?;
        Ok(Self {
            path,
            attempts: Default::default(),
            sessions: Default::default(),
        })
    }

    pub fn valid(&self, token: &str) -> bool {
        self.sessions
            .lock()
            .unwrap()
            .get(token)
            .is_some_and(|end| *end > Instant::now())
    }

    pub fn logout(&self, token: &str) {
        self.sessions.lock().unwrap().remove(token);
    }

    async fn verify(&self, password: String) -> Result<bool, ApiError> {
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || {
            let stored = fs::read_to_string(path).map_err(internal)?;
            let hash = PasswordHash::new(&stored).map_err(internal)?;
            Ok(Argon2::default()
                .verify_password(password.as_bytes(), &hash)
                .is_ok())
        })
        .await
        .map_err(internal)?
    }

    pub async fn login(&self, ip: IpAddr, password: String) -> Result<String, ApiError> {
        let mut attempts = self
            .attempts
            .try_lock()
            .map_err(|_| ApiError(StatusCode::TOO_MANY_REQUESTS, "正在验证密码，请稍后再试"))?;
        attempts.record(ip, Instant::now())?;
        if password.len() > 128 || !self.verify(password).await? {
            return Err(denied());
        }
        attempts.0.retain(|(addr, _)| *addr != ip);
        let mut bytes = [0; 32];
        OsRng.fill_bytes(&mut bytes);
        let token: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        let mut sessions = self.sessions.lock().unwrap();
        if sessions.len() >= 8 {
            let oldest = sessions
                .iter()
                .min_by_key(|(_, end)| **end)
                .unwrap()
                .0
                .clone();
            sessions.remove(&oldest);
        }
        sessions.insert(
            token.clone(),
            Instant::now() + Duration::from_secs(LIFETIME),
        );
        Ok(token)
    }

    pub async fn change(
        &self,
        ip: IpAddr,
        token: &str,
        current: String,
        password: String,
    ) -> Result<(), ApiError> {
        let mut attempts = self
            .attempts
            .try_lock()
            .map_err(|_| ApiError(StatusCode::TOO_MANY_REQUESTS, "正在验证密码，请稍后再试"))?;
        if !self.valid(token) {
            return Err(denied());
        }
        if !(12..=128).contains(&password.len()) {
            return Err(invalid("密码长度须为 12–128 字节"));
        }
        attempts.record(ip, Instant::now())?;
        if current.len() > 128 || !self.verify(current).await? {
            return Err(invalid("当前密码错误"));
        }
        attempts.0.retain(|(addr, _)| *addr != ip);
        let path = self.path.clone();
        tokio::task::spawn_blocking(move || save(&path, &password))
            .await
            .map_err(internal)?
            .map_err(internal)?;
        self.sessions.lock().unwrap().clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn throttle_expires_and_does_not_block_other_addresses() {
        let ip = "127.0.0.1".parse().unwrap();
        let now = Instant::now();
        let mut attempts = Attempts::default();
        for _ in 0..5 {
            attempts.record(ip, now).unwrap();
        }
        assert_eq!(
            attempts.record(ip, now).unwrap_err().0,
            StatusCode::TOO_MANY_REQUESTS
        );
        attempts.record("::1".parse().unwrap(), now).unwrap();
        attempts.record(ip, now + Duration::from_secs(60)).unwrap();
    }
}
