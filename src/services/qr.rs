use super::session::access_token;
use crate::core::models::{Account, QrGeoInfo};
use crate::net::riot_api::RiotApiClient;

pub(crate) struct Request {
    pub location: String,
    pub maps_url: Option<String>,
    pub timestamp_ms: Option<i64>,
}

pub(crate) async fn fetch(
    api: &RiotApiClient,
    account: &mut Account,
    suuid: &str,
    cluster: &str,
    reverse_geocode_enabled: bool,
) -> anyhow::Result<Request> {
    let token = access_token(api, account).await?;
    let info = api.qr_session_info(token, suuid, cluster).await?;
    let geo = QrGeoInfo::from_session_info(&info);
    let (location, maps_url) = match (geo.lat, geo.lon) {
        (Some(lat), Some(lon)) => {
            let resolved = if reverse_geocode_enabled {
                api.reverse_geocode(&lat, &lon).await
            } else {
                None
            };
            (
                resolved.unwrap_or_else(|| format!("{lat}, {lon}")),
                Some(format!("https://www.google.com/maps?q={lat},{lon}")),
            )
        }
        _ => ("Unknown".to_string(), None),
    };
    Ok(Request {
        location,
        maps_url,
        timestamp_ms: geo.timestamp_ms,
    })
}

pub(crate) async fn approve(
    api: &RiotApiClient,
    token: &str,
    suuid: &str,
    cluster: &str,
) -> anyhow::Result<bool> {
    let body = api.qr_approve(token, suuid, cluster, true).await?;
    Ok(body.get("success").and_then(|v| v.as_bool()) == Some(true)
        || body.as_object().is_some_and(|m| m.is_empty()))
}
