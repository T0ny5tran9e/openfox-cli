//! ContentsStore reads: GET the registry file from the default branch,
//! decode base64, parse records, report the blob SHA precondition.

use base64::Engine as _;
use serde::Deserialize;

use crate::contents::ContentsStore;
use crate::error::{DeployError, redact, trim_message};
use crate::registry::{DeploymentRecord, parse_records};

#[derive(Debug, Deserialize)]
struct GetContentsWire {
    sha: Option<String>,
    content: Option<String>,
}

impl ContentsStore {
    pub(crate) async fn get_current(
        &self,
    ) -> Result<(Vec<DeploymentRecord>, Option<String>), DeployError> {
        let url = self.contents_url(true);
        let response = self
            .request(reqwest::Method::GET, &url)
            .send()
            .await
            .map_err(|e| self.transport_error(&e))?;
        let status = response.status().as_u16();
        let body = response
            .text()
            .await
            .map_err(|e| self.transport_error(&e))?;
        if status == 404 {
            return Ok((Vec::new(), None));
        }
        if !(200..300).contains(&status) {
            return Err(self.api_error(status, &body));
        }
        let wire: GetContentsWire = serde_json::from_str(&body).map_err(|e| {
            DeployError::Registry(format!(
                "contents response parse error: {}",
                trim_message(&redact(
                    &e.to_string(),
                    std::slice::from_ref(self.token_value())
                ))
            ))
        })?;
        let Some(content) = wire.content else {
            return Err(DeployError::Registry(
                "contents response has no content (file too large for API?)".to_owned(),
            ));
        };
        let compact: String = content.chars().filter(|c| !c.is_whitespace()).collect();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(compact.as_bytes())
            .map_err(|e| DeployError::Registry(format!("registry content is not base64: {e}")))?;
        let text = String::from_utf8(bytes)
            .map_err(|e| DeployError::Registry(format!("registry content is not UTF-8: {e}")))?;
        let records = if text.trim().is_empty() {
            Vec::new()
        } else {
            parse_records(&text)?
        };
        Ok((records, wire.sha))
    }
}
