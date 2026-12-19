use std::net::SocketAddr;

use hippocampus::schemas::ErrorBody;
use serde_json::json;

use super::TestCloud;

pub const JSON: &str = "application/json";

pub struct WebReply {
    pub status: u16,
    pub headers: ureq::http::HeaderMap,
    pub body: Vec<u8>,
}

impl WebReply {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn error(&self) -> ErrorBody {
        serde_json::from_slice(&self.body).unwrap()
    }

    pub fn cookie_pair(&self) -> String {
        let set = self.header("set-cookie").expect("set-cookie");
        set.split(';').next().unwrap().to_owned()
    }
}

pub async fn web_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    cookie: Option<&str>,
    origin: Option<&str>,
    content_type: Option<&str>,
    body: Option<&str>,
) -> WebReply {
    let url = format!("http://{addr}{path}");
    let method = method.to_owned();
    let [cookie, origin, content_type, body] =
        [cookie, origin, content_type, body].map(|v| v.map(str::to_owned));
    tokio::task::spawn_blocking(move || {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .max_redirects(0)
            .proxy(None)
            .build()
            .into();
        let mut req = ureq::http::Request::builder()
            .method(method.as_str())
            .uri(&url);
        for (name, value) in [
            ("Cookie", &cookie),
            ("Origin", &origin),
            ("Content-Type", &content_type),
        ] {
            if let Some(value) = value {
                req = req.header(name, value.as_str());
            }
        }
        let request = req.body(body.unwrap_or_default().into_bytes()).unwrap();
        let mut response = agent.run(request).unwrap();
        WebReply {
            status: response.status().as_u16(),
            headers: response.headers().clone(),
            body: response.body_mut().read_to_vec().unwrap(),
        }
    })
    .await
    .unwrap()
}

pub fn same_origin(addr: SocketAddr) -> String {
    format!("http://{addr}")
}

pub async fn login_with(addr: SocketAddr, password: &str) -> WebReply {
    let body = json!({ "password": password }).to_string();
    let origin = same_origin(addr);
    web_request(
        addr,
        "POST",
        "/api/session",
        None,
        Some(&origin),
        Some(JSON),
        Some(&body),
    )
    .await
}

pub async fn login(cloud: &TestCloud) -> String {
    let reply = login_with(cloud.addr, &cloud.password).await;
    assert_eq!(reply.status, 200, "{}", reply.text());
    reply.cookie_pair()
}

pub async fn get(addr: SocketAddr, path: &str, cookie: Option<&str>) -> WebReply {
    web_request(addr, "GET", path, cookie, None, None, None).await
}
