#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    Tcp(String),
    Unix(String),
}

pub fn parse_endpoint(raw: &str) -> Result<Endpoint, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("endpoint address cannot be empty".to_string());
    }
    if let Some(rest) = trimmed.strip_prefix("tcp://") {
        if rest.is_empty() {
            return Err("tcp:// endpoint is missing host:port".to_string());
        }
        return Ok(Endpoint::Tcp(rest.to_string()));
    }
    if let Some(rest) = trimmed.strip_prefix("unix://") {
        if rest.is_empty() {
            return Err("unix:// endpoint is missing socket path".to_string());
        }
        return Ok(Endpoint::Unix(rest.to_string()));
    }
    if let Some((scheme, _)) = trimmed.split_once("://") {
        return Err(format!("unsupported endpoint scheme '{scheme}://'"));
    }
    Ok(Endpoint::Tcp(trimmed.to_string()))
}

pub fn normalize_tcp_addr(raw: &str) -> Result<String, String> {
    match parse_endpoint(raw)? {
        Endpoint::Tcp(addr) => Ok(addr),
        Endpoint::Unix(path) => Err(format!(
            "unix:// endpoints are not supported in rig v0.1 (got unix://{path}); use tcp://host:port or host:port"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tcp_and_bare_and_unix() {
        assert_eq!(
            parse_endpoint("tcp://127.0.0.1:7700").unwrap(),
            Endpoint::Tcp("127.0.0.1:7700".to_string())
        );
        assert_eq!(
            parse_endpoint("127.0.0.1:7700").unwrap(),
            Endpoint::Tcp("127.0.0.1:7700".to_string())
        );
        assert_eq!(
            parse_endpoint("unix:///tmp/rig.sock").unwrap(),
            Endpoint::Unix("/tmp/rig.sock".to_string())
        );
        assert!(normalize_tcp_addr("tcp://127.0.0.1:7700").is_ok());
        assert!(normalize_tcp_addr("unix:///tmp/rig.sock").is_err());
    }
}
