use serde_json as A;
use std::env;
use std::option::Option;
use std::str::FromStr;
use std::string::String;

pub fn resolve_env<T, F>(key: String, default: F) -> T
where
    F: FnOnce() -> T,
    T: FromStrExt,
{
    let envVar = env::var(key);
    match envVar {
        Ok(val) => T::from_str(&val).unwrap_or_else(|_| default()),
        Err(_) => default(),
    }
}

// impl<T: FromStr> FromStr for Option<T> {
//     type Err = A::Error;

//     fn from_str(s: &str) -> Result<Self, Self::Err> {
//         Ok(Some(s.to_string()))
//     }
// }

pub trait FromStrExt {
    type Error;
    fn from_str(s: &str) -> Result<Self, Self::Error>
    where
        Self: Sized;
}

// impl<T: FromStr> FromStrExt for T
// where
//     <T as FromStr>::Err: std::fmt::Debug,
// {
//     type Error = <T as FromStr>::Err;
//     fn from_str(s: &str) -> Result<Self, Self::Error> {
//         Ok(s.parse().unwrap())
//     }
// }

impl<T: FromStr> FromStrExt for Option<T>
where
    <T as FromStr>::Err: std::fmt::Debug,
{
    type Error = <T as FromStr>::Err;
    fn from_str(s: &str) -> Result<Self, Self::Error> {
        Ok(Some(s.parse().unwrap()))
    }
}

impl FromStrExt for String {
    type Error = A::Error;

    fn from_str(s: &str) -> Result<Self, Self::Error> {
        Ok(s.to_string())
    }
}

impl FromStrExt for i32 {
    type Error = A::Error;

    fn from_str(s: &str) -> Result<Self, Self::Error> {
        Ok(s.parse().unwrap())
    }
}

pub fn groovy_executor_url() -> String {
    resolve_env("GROOVY_RUNNER_HOST".to_string(), || {
        "localhost:8085".to_string()
    })
}

/// The token the Groovy runner requires on script evaluation, sent in [`GROOVY_RUNNER_AUTH_HEADER`].
/// Unset or blank sends no token, which the runner rejects.
pub fn groovy_runner_auth_token() -> Option<String> {
    env::var("GROOVY_RUNNER_AUTH_TOKEN")
        .ok()
        .map(|token| token.trim().to_string())
        .filter(|token| !token.is_empty())
}

pub const GROOVY_RUNNER_AUTH_HEADER: &str = "x-groovy-runner-token";

impl FromStrExt for bool {
    type Error = String;

    fn from_str(s: &str) -> Result<Self, Self::Error> {
        match s.to_lowercase().as_str() {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(format!("Invalid boolean value: {}", s)),
        }
    }
}

pub fn enable_merchant_config_entity_lookup() -> bool {
    resolve_env("ENABLE_MERCHANT_CONFIG_ENTITY_LOOKUP".to_string(), || false)
}
