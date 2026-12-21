// SPDX-License-Identifier: MPL-2.0
//
// Copyright (c) 2026 AlbusPhos <owo.zzz@proton.me>
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

use crate::submit;
use anyhow::{Result, anyhow, ensure};
use axum::body::Bytes;
use axum::extract::Query;
use axum::http::HeaderMap;
use axum::response::{IntoResponse, Redirect};
use axum::routing::post;
use axum::{Router, body::Body, routing::get};
use base64::{Engine as _, engine::general_purpose::URL_SAFE as base64};
use obfstr::obfstr;
use rand::random;
use reqwest::StatusCode;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU16, Ordering};

async fn root() {}
async fn echo(headers: HeaderMap, body: Body) -> impl IntoResponse {
    (headers, body)
}
async fn query_echo(Query(params): Query<HashMap<String, String>>) -> String {
    params.get("msg").cloned().unwrap_or_default()
}
async fn zstd_roundtrip(body: Bytes) -> Result<Vec<u8>, StatusCode> {
    let decompressed =
        zstd::stream::decode_all(body.as_ref()).map_err(|_| StatusCode::BAD_REQUEST)?;
    let recompressed =
        zstd::bulk::compress(&decompressed, 6).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(recompressed)
}

pub static PORT: AtomicU16 = AtomicU16::new(0);

pub async fn service() {
    let app = Router::new()
        .layer(tower_http::compression::CompressionLayer::new())
        .route("/", get(root))
        .route(
            "/hello",
            get(|| async { obfstr!("Hello, World!").to_string() }),
        )
        .route("/echo", post(echo))
        .route("/query", get(query_echo))
        .route("/zstd", post(zstd_roundtrip))
        .route("/redirect", get(|| async { Redirect::temporary("/hello") }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().port();
    PORT.store(addr, Ordering::Relaxed);
    axum::serve(listener, app).await.unwrap();
}

fn url(path: &str) -> String {
    format!("http://127.0.0.1:{}{path}", PORT.load(Ordering::Relaxed))
}

pub async fn fetch_hello() -> Result<()> {
    if reqwest::get(url("/hello"))
        .await?
        .text()
        .await?
        .contains("Hello, World!")
    {
        Ok(())
    } else {
        Err(anyhow!("Got unexpected response!"))
    }
}
submit!(fetch_hello);
pub async fn fetch_echo() -> Result<()> {
    let key = random::<[u8; 12]>();
    let resp = reqwest::Client::new()
        .post(url("/echo"))
        .body(key.to_vec())
        .header("key", base64.encode(key))
        .send()
        .await?;

    let h = resp
        .headers()
        .get("key")
        .ok_or_else(|| anyhow!("missing key header"))?
        .to_str()?;

    ensure!(resp.status().is_success(), resp.status().to_string());
    ensure!(base64.decode(h)?.as_slice() == key, "Unexpected response!");
    ensure!(resp.bytes().await?.to_vec() == key);

    Ok(())
}
submit!(fetch_echo);
pub async fn fetch_status_codes() -> Result<()> {
    let client = reqwest::Client::new();

    let root_resp = client.get(url("/")).send().await?;
    ensure!(root_resp.status() == StatusCode::OK);
    ensure!(
        root_resp.bytes().await?.is_empty(),
        "Root body should be empty"
    );

    let not_found = client.get(url("/non_existent_path")).send().await?;
    ensure!(not_found.status() == StatusCode::NOT_FOUND);

    let method_not_allowed = client.get(url("/echo")).send().await?;
    ensure!(method_not_allowed.status() == StatusCode::METHOD_NOT_ALLOWED);

    Ok(())
}
submit!(fetch_status_codes);

pub async fn fetch_query_and_redirect() -> Result<()> {
    let client = reqwest::Client::new();
    let payload = "永和九年，歲在癸丑，暮春之初，會于會稽山陰之蘭亭，脩褉事也。";

    let text = client
        .get(url("/query"))
        .query(&[("msg", payload)])
        .send()
        .await?
        .text()
        .await?;
    ensure!(text == payload, "Query encoding mismatch: {text}");

    let redirected = client.get(url("/redirect")).send().await?.text().await?;
    ensure!(redirected.contains("Hello, World!"));

    Ok(())
}
submit!(fetch_query_and_redirect);

pub async fn fetch_large_payload() -> Result<()> {
    let large_data: Vec<u8> = (0..2 * 1024 * 1024).map(|_| random::<u8>()).collect();
    let resp = reqwest::Client::new()
        .post(url("/echo"))
        .body(large_data.clone())
        .send()
        .await?;

    ensure!(resp.status().is_success());
    ensure!(
        resp.bytes().await?.as_ref() == large_data.as_slice(),
        "Large payload corrupted"
    );

    Ok(())
}
submit!(fetch_large_payload);

pub async fn fetch_zstd() -> Result<()> {
    let mut raw = b"rust-axum-zstd-integration-test-payload-".repeat(2048);
    raw.extend_from_slice(&random::<[u8; 64]>());

    let compressed = zstd::bulk::compress(&raw, zstd::DEFAULT_COMPRESSION_LEVEL)?;
    ensure!(
        compressed.len() < raw.len(),
        "Compressed size ({}) should be smaller than raw ({})",
        compressed.len(),
        raw.len()
    );
    ensure!(
        compressed.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]),
        "Invalid zstd frame magic header"
    );

    let resp = reqwest::Client::new()
        .post(url("/zstd"))
        .header("content-type", "application/zstd")
        .body(compressed)
        .send()
        .await?;

    ensure!(resp.status().is_success(), resp.status().to_string());

    let resp_bytes = resp.bytes().await?;
    ensure!(
        resp_bytes.starts_with(&[0x28, 0xB5, 0x2F, 0xFD]),
        "Invalid response zstd magic header"
    );

    let restored = zstd::stream::decode_all(resp_bytes.as_ref())?;
    ensure!(restored == raw, "Zstd roundtrip payload mismatch!");

    Ok(())
}
submit!(fetch_zstd);
