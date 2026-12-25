use crate::{
    config::GlobalConfig,
    error::{self, ResultContainerExt},
};

#[derive(Clone, serde::Deserialize, Debug)]
#[serde(default)]
pub struct ApiClientConfig {
    pub client_idle_timeout: u64,
    pub pool_max_idle_per_host: usize,
}

#[derive(Clone)]
pub struct ApiClient {
    pub inner: reqwest::Client,
}

impl std::ops::Deref for ApiClient {
    type Target = reqwest::Client;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl ApiClient {
    #[allow(unused_mut)]
    pub fn new(
        global_config: &GlobalConfig,
    ) -> Result<Self, error::ContainerError<error::ApiClientError>> {
        let mut client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .pool_idle_timeout(std::time::Duration::from_secs(
                global_config.api_client.client_idle_timeout,
            ))
            .pool_max_idle_per_host(global_config.api_client.pool_max_idle_per_host);

        let client = client
            .build()
            .change_error(error::ApiClientError::ClientConstructionFailed)?;

        Ok(Self { inner: client })
    }
}
