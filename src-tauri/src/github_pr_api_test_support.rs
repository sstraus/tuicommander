//! A `PrApi` that sends through the real provider gateway to a loopback
//! server, so a test sees what the gateway cache answers. It differs from
//! `RepoApi` only in the URL base: `RepoApi` always targets an https host.
use super::{PrApi, rest_json};
use crate::github_account::GitHubAccount;
use crate::provider_gateway::contracts::Origin;
use crate::state::AppState;
use serde_json::Value;

pub(crate) struct GatewayApi<'a> {
    pub state: &'a AppState,
    pub account: GitHubAccount,
    /// `<server>/repos/<owner>/<repo>`
    pub base: String,
    pub origin: Origin,
}

impl GatewayApi<'_> {
    async fn send(
        &self,
        origin: Origin,
        method: &str,
        endpoint: &str,
        body: Value,
    ) -> Result<Value, String> {
        let method = reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())?;
        let request = self
            .state
            .http_client
            .request(method.clone(), format!("{}/{endpoint}", self.base));
        let request = if method == reqwest::Method::GET {
            request
        } else {
            request.json(&body)
        };
        rest_json(self.state, &self.account, origin, request)
            .await
            .map_err(Into::into)
    }
}

impl PrApi for GatewayApi<'_> {
    fn graphql(
        &self,
        _: &str,
        _: Value,
    ) -> impl std::future::Future<Output = Result<Value, String>> + Send {
        std::future::ready(Err("GraphQL is not part of this adapter".into()))
    }
    async fn rest(&self, method: &str, endpoint: &str, body: Value) -> Result<Value, String> {
        self.send(self.origin, method, endpoint, body).await
    }
    async fn read_current(&self, endpoint: &str) -> Result<Value, String> {
        self.send(self.origin.current(), "GET", endpoint, Value::Null)
            .await
    }
}
