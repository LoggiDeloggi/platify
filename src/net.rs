//! HTTP compartilhado. Os erros citam só o host: URLs e corpos podem levar segredos.

use crate::Res;
use serde_json::Value;
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

pub fn agent() -> ureq::Agent {
    config().build().into()
}

fn config() -> ureq::config::ConfigBuilder<ureq::typestate::AgentScope> {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        // TLS do Windows (SChannel): não precisa compilar biblioteca de criptografia em C.
        // PlatformVerifier = raízes do Windows; o padrão do ureq (lista Mozilla) recusa a cadeia da Epic.
        .tls_config(
            TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build(),
        )
}

fn host(url: &str) -> &str {
    url.split('/').nth(2).unwrap_or("?")
}

fn why(e: ureq::Error) -> String {
    use ureq::Error as E;
    match e {
        E::Io(e) => format!("Io: {:?}", e.kind()),
        E::Timeout(_) => "tempo esgotado".into(),
        E::HostNotFound => "servidor não encontrado".into(),
        // só estas variantes têm detalhe sem URL, token ou corpo
        // (Protocol fica de fora: o texto de um redirecionamento do servidor pode repetir segredos)
        E::NativeTls(e) => format!("NativeTls: {e}"),
        E::Tls(e) => format!("Tls: {e}"),
        E::Decompress(kind, e) => format!("Decompress {kind}: {e}"),
        E::LargeResponseHeader(got, max) => format!("LargeResponseHeader: {got} > {max}"),
        // nas demais, apenas o nome: BadUri, Protocol e afins podem carregar a URL
        other => {
            let debug = format!("{other:?}");
            debug.split(['(', ' ', '{']).next().unwrap_or("?").to_string()
        }
    }
}

pub(crate) fn fail(url: &str, e: ureq::Error) -> String {
    format!("falha de rede em {}: {}", host(url), why(e))
}

fn read(url: &str, result: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Res<(u16, Vec<u8>)> {
    let mut res = result.map_err(|e| fail(url, e))?;
    let status = res.status().as_u16();
    let body = res.body_mut().read_to_vec().map_err(|e| format!("{} (lendo o corpo)", fail(url, e)))?;
    Ok((status, body))
}

pub fn get(url: &str, query: &[(&str, &str)], headers: &[(&str, &str)]) -> Res<(u16, Vec<u8>)> {
    let mut req = agent().get(url);
    for (k, v) in query {
        req = req.query(*k, *v);
    }
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    read(url, req.call())
}

pub fn post_form(url: &str, form: &[(&str, &str)], headers: &[(&str, &str)]) -> Res<(u16, Vec<u8>)> {
    let mut req = agent().post(url);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    read(url, req.send_form(form.iter().copied()))
}

pub fn post_json(url: &str, body: &Value, headers: &[(&str, &str)]) -> Res<(u16, Vec<u8>)> {
    let mut req = agent().post(url).header("Content-Type", "application/json");
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    read(url, req.send(body.to_string()))
}

/// Imagem pública: só HTTPS, sem seguir redirecionamento, com tipo conferido e tamanho máximo.
pub fn image(url: &str, max: u64) -> Res<Vec<u8>> {
    let agent: ureq::Agent = config().https_only(true).max_redirects(0).build().into();
    let mut res = agent.get(url).call().map_err(|e| fail(url, e))?;
    let is_image = res.headers().get("content-type").is_some_and(|t| t.as_bytes().starts_with(b"image/"));
    if res.status().as_u16() != 200 || !is_image {
        return Err(format!("{} não devolveu uma imagem", host(url)));
    }
    let body = res.body_mut().with_config().limit(max).read_to_vec().map_err(|e| fail(url, e))?;
    match crate::cover::mime(&body) {
        Some(_) => Ok(body),
        None => Err(format!("{} devolveu um formato não aceito", host(url))),
    }
}

/// Exige HTTP 200 com JSON.
pub fn json(url: &str, response: Res<(u16, Vec<u8>)>) -> Res<Value> {
    let (status, body) = response?;
    if status != 200 {
        return Err(format!("{} respondeu HTTP {status}", host(url)));
    }
    serde_json::from_slice(&body).map_err(|_| format!("{} respondeu algo que não é JSON", host(url)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_never_carry_the_url() {
        let url = "https://h/x?key=SECRET";
        let message = fail(url, ureq::Error::BadUri(url.into()));
        assert_eq!(message, "falha de rede em h: BadUri");
    }
}
