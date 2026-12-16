use std::io;
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::RwLock;
use url::{Host, Url};

struct Policy {
    local_only: bool,
    local: Option<url::Origin>,
    online_maps: bool,
}

static POLICY: RwLock<Policy> = RwLock::new(Policy {
    local_only: false,
    local: None,
    online_maps: true,
});

pub fn apply(settings: &crate::model::Settings) {
    let local = direct_lan(&settings.server).map(|url| url.origin());
    *POLICY.write().unwrap() = Policy {
        local_only: settings.local_only,
        local,
        online_maps: settings.online_maps,
    };
}

// Literal private addresses keep Local only independent of DNS, even if a
// resolver returns different addresses over time. Origins include the port.
pub fn direct_lan(address: &str) -> Option<Url> {
    let url = crate::synology::server(address).ok()?;
    match url.host()? {
        Host::Ipv4(ip) if ip.is_private() || cfg!(test) && ip.is_loopback() => Some(url),
        Host::Ipv6(ip) if ip.is_unique_local() || cfg!(test) && ip.is_loopback() => Some(url),
        _ => None,
    }
}

pub fn nas_allowed(address: &str) -> bool {
    #[cfg(feature = "b7-unlock-dev")]
    if crate::nas_tls::is_encrypted_locked() {
        return false;
    }
    let policy = POLICY.read().unwrap();
    !policy.local_only || matches_local(address, policy.local.as_ref())
}

fn matches_local(address: &str, local: Option<&url::Origin>) -> bool {
    Url::parse(address)
        .ok()
        .is_some_and(|url| Some(&url.origin()) == local && local.is_some())
}

pub fn maps_allowed() -> bool {
    let policy = POLICY.read().unwrap();
    policy.online_maps && !policy.local_only
}

pub fn resolve_map(address: &str) -> io::Result<Vec<SocketAddr>> {
    if !maps_allowed() {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    Ok(address.to_socket_addrs()?.collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runtime_local_policy_allows_only_the_configured_socket() {
        const CHILD: &str = "UXPHOTOS_TEST_LOCAL_POLICY_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "network::tests::runtime_local_policy_allows_only_the_configured_socket",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                child.status.success(),
                "{}\n{}",
                String::from_utf8_lossy(&child.stdout),
                String::from_utf8_lossy(&child.stderr)
            );
            return;
        }
        use crate::synology::{Client, Error};
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        let allowed = TcpListener::bind("127.0.0.1:0").unwrap();
        let denied = TcpListener::bind("127.0.0.1:0").unwrap();
        denied.set_nonblocking(true).unwrap();
        let server = format!("http://{}/", allowed.local_addr().unwrap());
        let redirect = format!("http://{}/", denied.local_addr().unwrap());
        apply(&crate::model::Settings {
            server: server.clone(),
            local_only: true,
            online_maps: true,
            ..Default::default()
        });
        assert_eq!(Client::test(&redirect), Err(Error::LocalOnly));
        assert_eq!(
            resolve_map("no.dns.request.invalid:443")
                .unwrap_err()
                .kind(),
            io::ErrorKind::PermissionDenied
        );
        std::thread::scope(|scope| {
            let other = redirect.clone();
            scope.spawn(move || {
                let (mut client, _) = allowed.accept().unwrap();
                let mut request = [0; 4096];
                let size = client.read(&mut request).unwrap();
                assert!(request[..size].starts_with(b"GET /webapi/query.cgi?"));
                write!(client, "HTTP/1.1 302 Found\r\nLocation: {other}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            });
            assert_eq!(Client::test(&server), Err(Error::Network));
        });
        assert_eq!(
            denied.accept().unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
    }

    #[test]
    fn local_mode_keeps_only_the_configured_literal_origin() {
        let origin = direct_lan("https://192.168.10.2:5001/").unwrap().origin();
        assert!(matches_local(
            "https://192.168.10.2:5001/webapi/query.cgi",
            Some(&origin)
        ));
        for other in [
            "https://192.168.10.3:5001/",
            "https://192.168.10.2/",
            "http://192.168.10.2:5001/",
            "https://nas.example:5001/",
        ] {
            assert!(!matches_local(other, Some(&origin)));
        }
        assert!(direct_lan("https://[fd00::b]/").is_some());
        assert!(direct_lan("https://[2001:4860::1]/").is_none());
        assert!(direct_lan("https://[::ffff:192.168.10.2]/").is_none());
        assert!(direct_lan("https://nas.example/").is_none());
        assert!(direct_lan("https://169.254.169.254/").is_none());
        assert!(!matches_local("https://192.168.10.2:5001/", None));
    }
}
