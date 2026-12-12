//! wss:// with the `tls` feature (GNA-T-0019): a server whose certificate
//! comes from a private CA is trusted only through `Config::ca_pem`.
#![cfg(not(target_arch = "wasm32"))]
#![cfg(feature = "tls")]

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use gna_runtime::{Client, Config, Error};
use rcgen::{BasicConstraints, CertificateParams, IsCa, Issuer, KeyPair};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::{self, pki_types::PrivateKeyDer};

/// A wss echo server on a free port. Gives its port and the CA PEM.
async fn echo_server() -> (u16, String) {
    let ca_key = KeyPair::generate().unwrap();
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_cert = ca_params.self_signed(&ca_key).unwrap();
    let issuer = Issuer::from_params(&ca_params, &ca_key);
    let leaf_key = KeyPair::generate().unwrap();
    let leaf = CertificateParams::new(vec!["localhost".to_owned()])
        .unwrap()
        .signed_by(&leaf_key, &issuer)
        .unwrap();

    let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let server = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![leaf.der().clone()],
            PrivateKeyDer::Pkcs8(leaf_key.serialize_der().into()),
        )
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(server));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((tcp, _)) = listener.accept().await {
            let acceptor = acceptor.clone();
            tokio::spawn(async move {
                let Ok(tls) = acceptor.accept(tcp).await else {
                    return;
                };
                let Ok(mut ws) = tokio_tungstenite::accept_async(tls).await else {
                    return;
                };
                while let Some(Ok(msg)) = ws.next().await {
                    if msg.is_text() && ws.send(msg).await.is_err() {
                        break;
                    }
                }
            });
        }
    });
    (port, ca_cert.pem())
}

#[tokio::test]
async fn wss_works_with_a_ca_from_the_config() {
    let (port, ca) = echo_server().await;
    let config = Config::new(format!("wss://localhost:{port}/")).ca_pem(ca);
    let mut client: Client<Value, Value> = Client::connect(config).await.unwrap();
    client.send(&json!({ "type": "ping" })).unwrap();
    let back = tokio::time::timeout(Duration::from_secs(5), client.recv())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(back, json!({ "type": "ping" }));
}

#[tokio::test]
async fn wss_refuses_an_unknown_ca() {
    let (port, _) = echo_server().await;
    let config = Config::new(format!("wss://localhost:{port}/"));
    let err = Client::<Value, Value>::connect(config).await.err().unwrap();
    let Error::Connect(message) = &err else {
        panic!("{err:?}")
    };
    assert!(message.to_lowercase().contains("certificate"), "{message}");
}

#[tokio::test]
async fn a_bad_ca_fails_connect() {
    let config = Config::new("wss://localhost:1/").ca_pem("not a certificate");
    let err = Client::<Value, Value>::connect(config).await.err();
    // Text with no PEM block gives no certificate; the connect then fails.
    assert!(err.is_some());
}
