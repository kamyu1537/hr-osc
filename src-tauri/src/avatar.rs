use mdns_sd::{ServiceDaemon, ServiceEvent};
use once_cell::sync::Lazy;
use reqwest::{redirect::Policy, Client, Url};
use serde::Deserialize;
use std::{collections::HashMap, sync::Mutex, time::Duration};

static PORTS: Lazy<Mutex<HashMap<String, u16>>> = Lazy::new(Default::default);

fn is_vrchat(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with("vrchat-client")
}

static DISCOVERY: Lazy<Option<ServiceDaemon>> = Lazy::new(|| {
    let daemon = ServiceDaemon::new().ok()?;
    daemon.enable_interface(mdns_sd::IfKind::LoopbackV4).ok()?;
    let events = daemon.browse("_oscjson._tcp.local.").ok()?;
    std::thread::spawn(move || {
        while let Ok(event) = events.recv() {
            match event {
                ServiceEvent::ServiceResolved(info) if is_vrchat(info.get_fullname()) => {
                    PORTS
                        .lock()
                        .unwrap()
                        .insert(info.get_fullname().into(), info.get_port());
                }
                ServiceEvent::ServiceRemoved(_, name) => {
                    PORTS.lock().unwrap().remove(&name);
                }
                _ => {}
            }
        }
    });
    Some(daemon)
});

#[derive(Deserialize)]
#[serde(rename_all = "UPPERCASE")]
struct Host {
    name: String,
    osc_port: u16,
}

#[derive(Deserialize)]
struct Parameter {
    #[serde(rename = "TYPE")]
    kind: String,
    #[serde(rename = "VALUE")]
    value: [i32; 1],
}

async fn read_max(client: &Client, port: u16, osc_port: u16, path: &str) -> Option<i32> {
    // Only use the advertised port. Never follow an advertised host or redirect.
    let mut url = Url::parse(&format!("http://127.0.0.1:{port}/")).ok()?;
    let host: Host = client
        .get(url.join("?HOST_INFO").ok()?)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    if !is_vrchat(&host.name) || host.osc_port != osc_port {
        return None;
    }
    let name = path.strip_prefix("/avatar/parameters/")?;
    if name.is_empty() || name.split('/').any(|s| matches!(s, "." | "..")) {
        return None;
    }
    url.path_segments_mut().ok()?.extend(path[1..].split('/'));
    let node: Parameter = client
        .get(url)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    (node.kind == "i" && node.value[0] > 0).then_some(node.value[0])
}

#[tauri::command]
pub async fn avatar_max(port: u16, path: String) -> Option<i32> {
    DISCOVERY.as_ref()?;
    let ports: Vec<_> = PORTS.lock().unwrap().values().copied().collect();
    let client = Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .build()
        .ok()?;
    let mut queries = tokio::task::JoinSet::new();
    for query_port in ports {
        let (client, path) = (client.clone(), path.clone());
        queries.spawn(async move { read_max(&client, query_port, port, &path).await });
    }
    tokio::time::timeout(Duration::from_millis(800), async {
        while let Some(result) = queries.join_next().await {
            if let Ok(Some(value)) = result {
                return Some(value);
            }
        }
        None
    })
    .await
    .unwrap_or(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{routing::get, Json, Router};
    use serde_json::json;

    #[tokio::test]
    async fn sends_percent_as_osc_float_on_the_configured_path() {
        let receiver = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = receiver.local_addr().unwrap().port();
        let path = "/avatar/parameters/custom_percent";
        for value in [0.6, 0.45] {
            crate::send_float("127.0.0.1".into(), port, path.into(), value)
                .await
                .unwrap();
            let mut buf = [0; 256];
            let size = tokio::time::timeout(Duration::from_secs(1), receiver.recv(&mut buf))
                .await
                .unwrap()
                .unwrap();
            let (_, rosc::OscPacket::Message(msg)) =
                rosc::decoder::decode_udp(&buf[..size]).unwrap()
            else {
                panic!("expected OSC message");
            };
            assert_eq!(msg.addr, path);
            assert_eq!(msg.args, [rosc::OscType::Float(value)]);
        }
    }

    #[tokio::test]
    async fn reads_only_positive_ints_from_the_matching_vrchat_client() {
        let app = Router::new()
            .route(
                "/",
                get(|uri: axum::http::Uri| async move {
                    assert_eq!(uri.query(), Some("HOST_INFO"));
                    Json(json!({"NAME":"VRChat-Client-Salt","OSC_PORT":9000}))
                }),
            )
            .route(
                "/avatar/parameters/{name}",
                get(
                    |axum::extract::Path(name): axum::extract::Path<String>| async move {
                        Json(match name.as_str() {
                            "hr_max" => json!({"TYPE":"i","VALUE":[150]}),
                            "custom max" => json!({"TYPE":"i","VALUE":[180]}),
                            "float" => json!({"TYPE":"f","VALUE":[150]}),
                            "fraction" => json!({"TYPE":"i","VALUE":[150.5]}),
                            "negative" => json!({"TYPE":"i","VALUE":[-1]}),
                            "zero" => json!({"TYPE":"i","VALUE":[0]}),
                            _ => json!({}),
                        })
                    },
                ),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = Client::builder().no_proxy().build().unwrap();
        for (name, expected) in [
            ("hr_max", Some(150)),
            ("custom max", Some(180)),
            ("float", None),
            ("fraction", None),
            ("negative", None),
            ("zero", None),
            ("missing", None),
        ] {
            let path = format!("/avatar/parameters/{name}");
            assert_eq!(
                read_max(&client, port, 9000, &path).await,
                expected,
                "{name}"
            );
        }
        assert_eq!(
            read_max(&client, port, 9002, "/avatar/parameters/hr_max").await,
            None
        );
        server.abort();
    }
}
