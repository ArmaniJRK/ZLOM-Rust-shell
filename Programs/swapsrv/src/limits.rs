//! Limity per użytkownik/token SWAPSRV: szybkość zapytań, transfer,
//! maksymalny rozmiar artefaktu i quota przechowywanych bajtów.
//!
//! Limity ustawia się w configu .rdza: blok `limits { ... }` to
//! wartości domyślne dla wszystkich (też anonimowych na localhost
//! i starego pojedynczego tokenu), a powtarzane bloki
//! `user { name = "..." token = "..." upload = true ... }`
//! nadpisują je dla konkretnego użytkownika. Brak pola = bez limitu
//! (zachowanie sprzed wprowadzenia limitów).
//!
//! Okno szybkości/transferu to przesuwne 60 s w pamięci procesu
//! (restart serwera zeruje liczniki). Quota jest trwała: liczona
//! z artefaktów, których metadata `owner` wskazuje użytkownika,
//! więc przeżywa restart.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Limits {
    /// Maksymalna liczba zapytań na minutę (przesuwne okno 60 s).
    pub rate_per_minute: Option<u64>,
    /// Maksymalna suma bajtów pobrań+publikacji na minutę.
    pub transfer_bytes_per_minute: Option<u64>,
    /// Maksymalny rozmiar pojedynczego artefaktu (PUT i GET).
    pub max_artifact_bytes: Option<u64>,
    /// Maksymalna suma bajtów artefaktów należących do użytkownika.
    pub quota_bytes: Option<u64>,
}

impl Limits {
    pub fn is_unlimited(&self) -> bool {
        self.rate_per_minute.is_none()
            && self.transfer_bytes_per_minute.is_none()
            && self.max_artifact_bytes.is_none()
            && self.quota_bytes.is_none()
    }

    /// Limity użytkownika nałożone na domyślne: pole ustawione
    /// u użytkownika wygrywa, brakujące dziedziczy domyślne.
    pub fn effective(&self, user: &Limits) -> Limits {
        Limits {
            rate_per_minute: user.rate_per_minute.or(self.rate_per_minute),
            transfer_bytes_per_minute: user
                .transfer_bytes_per_minute
                .or(self.transfer_bytes_per_minute),
            max_artifact_bytes: user.max_artifact_bytes.or(self.max_artifact_bytes),
            quota_bytes: user.quota_bytes.or(self.quota_bytes),
        }
    }
}

/// Konto użytkownika: własny token, zgoda na publikację i limity.
/// Domyślnie `upload = false` — publikacja wymaga jawnej zgody,
/// tak samo jak globalne `upload = true` w bloku server.
#[derive(Debug, Clone)]
pub struct UserAccount {
    pub name: String,
    pub token: String,
    pub upload: bool,
    pub limits: Limits,
}

/// Rozpoznana tożsamość zapytania (użytkownik, stary pojedynczy
/// token albo anonimowy localhost bez żadnego tokenu w configu).
#[derive(Debug, Clone)]
pub struct Identity {
    pub name: String,
    pub upload: bool,
    pub authenticated: bool,
    pub limits: Limits,
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

const WINDOW_SECS: u64 = 60;

#[derive(Default)]
struct Bucket {
    /// (czas unix, bajty transferu, czy liczy się jako zapytanie)
    events: VecDeque<(u64, u64, bool)>,
    /// Liczniki utrzymywane przyrostowo: zliczanie zdarzeń przy
    /// każdym zapytaniu było O(n) i dawało O(n^2) przy dużym limicie.
    requests: u64,
    transfer: u64,
}

impl Bucket {
    fn prune(&mut self, now: u64) {
        while let Some(&(ts, bytes, req)) = self.events.front() {
            if ts + WINDOW_SECS <= now {
                self.events.pop_front();
                self.transfer = self.transfer.saturating_sub(bytes);
                if req {
                    self.requests = self.requests.saturating_sub(1);
                }
            } else {
                break;
            }
        }
    }
    fn retry_after(&self, now: u64) -> u64 {
        self.events
            .front()
            .map(|(ts, _, _)| (ts + WINDOW_SECS).saturating_sub(now).max(1))
            .unwrap_or(1)
    }
}

/// Liczniki szybkości/transferu per klucz (użytkownik albo IP
/// dla zapytań bez poprawnego tokenu). Współdzielony między wątkami.
#[derive(Default)]
pub struct RateLimiter {
    buckets: Mutex<HashMap<String, Bucket>>,
}

impl RateLimiter {
    pub fn new() -> RateLimiter {
        RateLimiter::default()
    }

    /// Rejestruje zapytanie; Err(retry_after_secs), gdy limit
    /// zapytań na minutę jest już wyczerpany (zapytanie odrzucone
    /// nie jest liczone, więc okno się nie wydłuża w nieskończoność).
    /// Usuwa puste/przeterminowane wiadra, gdy mapa rośnie:
    /// klucze per IP (nieudane autoryzacje z wielu adresów IPv6)
    /// inaczej zostawały w pamięci na zawsze.
    fn sweep(buckets: &mut HashMap<String, Bucket>, now: u64) {
        if buckets.len() > 4096 {
            buckets.retain(|_, bucket| {
                bucket.prune(now);
                !bucket.events.is_empty()
            });
        }
    }

    pub fn check_request(&self, key: &str, limit: Option<u64>, now: u64) -> Result<(), u64> {
        let Some(limit) = limit else { return Ok(()) };
        let mut buckets = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        Self::sweep(&mut buckets, now);
        let bucket = buckets.entry(key.to_string()).or_default();
        bucket.prune(now);
        if bucket.requests >= limit {
            return Err(bucket.retry_after(now));
        }
        bucket.events.push_back((now, 0, true));
        bucket.requests += 1;
        Ok(())
    }

    /// Rejestruje transfer `bytes` (pobranie albo publikacja);
    /// Err(retry_after_secs), gdy suma z ostatniej minuty
    /// przekroczyłaby limit. Odrzucony transfer nie jest liczony.
    pub fn check_transfer(
        &self,
        key: &str,
        limit: Option<u64>,
        bytes: u64,
        now: u64,
    ) -> Result<(), u64> {
        let Some(limit) = limit else { return Ok(()) };
        let mut buckets = self.buckets.lock().unwrap_or_else(|e| e.into_inner());
        Self::sweep(&mut buckets, now);
        let bucket = buckets.entry(key.to_string()).or_default();
        bucket.prune(now);
        if bucket.transfer.saturating_add(bytes) > limit {
            return Err(bucket.retry_after(now));
        }
        bucket.events.push_back((now, bytes, false));
        bucket.transfer = bucket.transfer.saturating_add(bytes);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_limit_window() {
        let rl = RateLimiter::new();
        assert!(rl.check_request("alice", Some(2), 1000).is_ok());
        assert!(rl.check_request("alice", Some(2), 1001).is_ok());
        // trzecie w tej samej minucie: odrzucone z retry-after
        let retry = rl.check_request("alice", Some(2), 1002).unwrap_err();
        assert!((1..=60).contains(&retry), "{retry}");
        // inny użytkownik ma własny licznik
        assert!(rl.check_request("bob", Some(2), 1002).is_ok());
        // brak limitu = zawsze OK
        for _ in 0..100 {
            assert!(rl.check_request("alice", None, 1002).is_ok());
        }
        // po przesunięciu okna znów wolno
        assert!(rl.check_request("alice", Some(2), 1061).is_ok());
    }

    #[test]
    fn transfer_limit_window() {
        let rl = RateLimiter::new();
        assert!(rl.check_transfer("alice", Some(10), 6, 1000).is_ok());
        assert!(rl.check_transfer("alice", Some(10), 4, 1000).is_ok());
        assert!(rl.check_transfer("alice", Some(10), 1, 1000).is_err());
        // transfer nie zjada limitu zapytań i odwrotnie
        assert!(rl.check_request("alice", Some(1), 1000).is_ok());
        assert!(rl.check_transfer("alice", Some(10), 1, 1061).is_ok());
    }

    #[test]
    fn effective_limits_merge() {
        let defaults = Limits {
            rate_per_minute: Some(60),
            quota_bytes: Some(1000),
            ..Limits::default()
        };
        let user = Limits {
            rate_per_minute: Some(5),
            max_artifact_bytes: Some(10),
            ..Limits::default()
        };
        let eff = defaults.effective(&user);
        assert_eq!(eff.rate_per_minute, Some(5));
        assert_eq!(eff.quota_bytes, Some(1000));
        assert_eq!(eff.max_artifact_bytes, Some(10));
        assert_eq!(eff.transfer_bytes_per_minute, None);
        assert!(!eff.is_unlimited());
        assert!(Limits::default().is_unlimited());
    }
    #[test]
    fn buckets_are_evicted_after_window() {
        let rl = RateLimiter::new();
        for i in 0..5000 {
            assert!(rl.check_request(&format!("ip:{i}"), Some(10), 1000).is_ok());
        }
        // Po oknie sweep usuwa przeterminowane wiadra zamiast
        // trzymać klucze per IP na zawsze.
        assert!(rl.check_request("ip:new", Some(10), 2000).is_ok());
        let buckets = rl.buckets.lock().unwrap();
        assert!(buckets.len() <= 2, "{}", buckets.len());
    }
}
