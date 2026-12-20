//! API tests for QXV DEX.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use qxv_dex::app;
use serde_json::{json, Value};
use tower::ServiceExt;

async fn get(path: &str) -> (StatusCode, Value) {
    let response = app()
        .oneshot(Request::builder().uri(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    (status, json)
}

async fn post_json(path: &str, payload: Value) -> (StatusCode, Value) {
    let response = app()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(path)
                .header("content-type", "application/json")
                .body(Body::from(payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let body = response.into_body().collect().await.unwrap().to_bytes();
    let json: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    (status, json)
}

#[tokio::test]
async fn health_returns_ok() {
    let (status, json) = get("/health").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["status"], "ok");
    assert_eq!(json["version"], "0.1.0");
}

// ---------- Orders commit ----------

#[tokio::test]
async fn order_commit_valid() {
    let (_, json) = post_json(
        "/orders",
        json!({
            "user": "@alice",
            "pair": "QXV/USD",
            "side": "buy",
            "price": "1.5",
            "amount": "100",
            "nonce": "n-1"
        }),
    )
    .await;
    assert_eq!(json["status"], "ok");
    assert!(json["order_id"].is_string());
    assert!(json["commitment"].is_string());
    assert!(json["reason"].is_null());
}

#[tokio::test]
async fn order_commit_invalid_user() {
    let (_, json) = post_json(
        "/orders",
        json!({
            "user": "alice",
            "pair": "QXV/USD",
            "side": "buy",
            "price": "1.5",
            "amount": "100",
            "nonce": "n-1"
        }),
    )
    .await;
    assert_eq!(json["reason"], "invalid_user");
}

#[tokio::test]
async fn order_commit_unsupported_pair() {
    let (_, json) = post_json(
        "/orders",
        json!({
            "user": "@alice",
            "pair": "DOGE/USD",
            "side": "buy",
            "price": "1.5",
            "amount": "100",
            "nonce": "n-1"
        }),
    )
    .await;
    assert_eq!(json["reason"], "unsupported_pair");
}

#[tokio::test]
async fn order_commit_invalid_side() {
    let (_, json) = post_json(
        "/orders",
        json!({
            "user": "@alice",
            "pair": "QXV/USD",
            "side": "hodl",
            "price": "1.5",
            "amount": "100",
            "nonce": "n-1"
        }),
    )
    .await;
    assert_eq!(json["reason"], "invalid_side");
}

#[tokio::test]
async fn order_commit_invalid_price() {
    let (_, json) = post_json(
        "/orders",
        json!({
            "user": "@alice",
            "pair": "QXV/USD",
            "side": "buy",
            "price": "-1",
            "amount": "100",
            "nonce": "n-1"
        }),
    )
    .await;
    assert_eq!(json["reason"], "invalid_price");
}

#[tokio::test]
async fn order_commit_empty_nonce() {
    let (_, json) = post_json(
        "/orders",
        json!({
            "user": "@alice",
            "pair": "QXV/USD",
            "side": "buy",
            "price": "1.5",
            "amount": "100",
            "nonce": ""
        }),
    )
    .await;
    assert_eq!(json["reason"], "empty_nonce");
}

// ---------- Reveal ----------

#[tokio::test]
async fn reveal_wrong_nonce_rejected() {
    let router = app();
    // commit
    let r = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/orders")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "user": "@alice",
                        "pair": "QXV/USD",
                        "side": "buy",
                        "price": "1.5",
                        "amount": "100",
                        "nonce": "n-1"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let b = r.into_body().collect().await.unwrap().to_bytes();
    let j: Value = serde_json::from_slice(&b).unwrap();
    let order_id = j["order_id"].as_str().unwrap().to_string();

    // reveal with wrong nonce
    let r = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/orders/{}/reveal", order_id))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "user": "@alice",
                        "pair": "QXV/USD",
                        "side": "buy",
                        "price": "1.5",
                        "amount": "100",
                        "nonce": "wrong-nonce"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let b = r.into_body().collect().await.unwrap().to_bytes();
    let j: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(j["status"], "rejected");
    assert_eq!(j["reason"], "commitment_mismatch");
}

#[tokio::test]
async fn reveal_correct_nonce_opens_order() {
    let router = app();
    let r = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/orders")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "user": "@alice",
                        "pair": "QXV/USD",
                        "side": "sell",
                        "price": "2.0",
                        "amount": "50",
                        "nonce": "n-2"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let b = r.into_body().collect().await.unwrap().to_bytes();
    let j: Value = serde_json::from_slice(&b).unwrap();
    let order_id = j["order_id"].as_str().unwrap().to_string();

    // reveal with correct nonce
    let r = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/orders/{}/reveal", order_id))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "user": "@alice",
                        "pair": "QXV/USD",
                        "side": "sell",
                        "price": "2.0",
                        "amount": "50",
                        "nonce": "n-2"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let b = r.into_body().collect().await.unwrap().to_bytes();
    let j: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(j["status"], "ok");

    // orderbook now shows it
    let r = router
        .oneshot(
            Request::builder()
                .uri("/orderbook/QXV/USD")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let b = r.into_body().collect().await.unwrap().to_bytes();
    let j: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(j["orders"].as_array().unwrap().len(), 1);
    assert_eq!(j["orders"][0]["side"], "sell");
    assert_eq!(j["orders"][0]["state"], "open");
}

#[tokio::test]
async fn committed_order_not_visible_in_orderbook() {
    let router = app();
    let r = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/orders")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "user": "@alice",
                        "pair": "QXV/USD",
                        "side": "buy",
                        "price": "1.5",
                        "amount": "100",
                        "nonce": "n-3"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let _ = r;

    let r = router
        .oneshot(
            Request::builder()
                .uri("/orderbook/QXV/USD")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let b = r.into_body().collect().await.unwrap().to_bytes();
    let j: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(j["orders"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn orderbook_unsupported_pair() {
    let (_, json) = get("/orderbook/DOGE/USD").await;
    assert_eq!(json["status"], "unsupported_pair");
    assert_eq!(json["orders"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn cancel_order_not_owner_rejected() {
    let router = app();
    let r = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/orders")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "user": "@alice",
                        "pair": "QXV/USD",
                        "side": "buy",
                        "price": "1.5",
                        "amount": "100",
                        "nonce": "n-4"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let b = r.into_body().collect().await.unwrap().to_bytes();
    let j: Value = serde_json::from_slice(&b).unwrap();
    let order_id = j["order_id"].as_str().unwrap().to_string();

    // cancel by bob
    let r = router
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/orders/{}", order_id))
                .header("content-type", "application/json")
                .body(Body::from(json!({ "user": "@bob" }).to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let b = r.into_body().collect().await.unwrap().to_bytes();
    let j: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(j["reason"], "not_owner");
}

// ---------- Pools ----------

#[tokio::test]
async fn pool_create_valid() {
    let (_, json) = post_json(
        "/pools",
        json!({
            "token_a": "QXV",
            "token_b": "USDT",
            "reserve_a": "10000",
            "reserve_b": "15000"
        }),
    )
    .await;
    assert_eq!(json["status"], "ok");
    assert!(json["pool_id"].is_string());
}

#[tokio::test]
async fn pool_create_same_token_rejected() {
    let (_, json) = post_json(
        "/pools",
        json!({
            "token_a": "QXV",
            "token_b": "QXV",
            "reserve_a": "10000",
            "reserve_b": "10000"
        }),
    )
    .await;
    assert_eq!(json["reason"], "same_token");
}

#[tokio::test]
async fn pool_create_zero_reserve_rejected() {
    let (_, json) = post_json(
        "/pools",
        json!({
            "token_a": "QXV",
            "token_b": "USDT",
            "reserve_a": "0",
            "reserve_b": "1000"
        }),
    )
    .await;
    assert_eq!(json["reason"], "invalid_reserve_a");
}

#[tokio::test]
async fn pool_create_unsupported_token() {
    let (_, json) = post_json(
        "/pools",
        json!({
            "token_a": "DOGE",
            "token_b": "USDT",
            "reserve_a": "1000",
            "reserve_b": "1000"
        }),
    )
    .await;
    assert_eq!(json["reason"], "unsupported_token_a");
}

#[tokio::test]
async fn pools_list_empty() {
    let (status, json) = get("/pools").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["status"], "ok");
    assert_eq!(json["pools"].as_array().unwrap().len(), 0);
}

// ---------- Swap ----------

async fn create_pool(router: &axum::Router) -> String {
    let r = router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/pools")
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "token_a": "QXV",
                        "token_b": "USDT",
                        "reserve_a": "10000",
                        "reserve_b": "15000"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let b = r.into_body().collect().await.unwrap().to_bytes();
    let j: Value = serde_json::from_slice(&b).unwrap();
    j["pool_id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn swap_valid_qxv_to_usdt() {
    let router = app();
    let pool_id = create_pool(&router).await;

    let r = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/pools/{}/swap", pool_id))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "token_in": "QXV",
                        "amount_in": "100"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let b = r.into_body().collect().await.unwrap().to_bytes();
    let j: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(j["status"], "ok");
    // constant product: 100 * 0.997 = 99.7 effective in; out = 99.7*15000/(10000+99.7) ≈ 148.5
    let out: f64 = j["amount_out"].as_str().unwrap().parse().unwrap();
    assert!(out > 147.0 && out < 150.0, "out={}", out);
}

#[tokio::test]
async fn swap_invalid_token_in_rejected() {
    let router = app();
    let pool_id = create_pool(&router).await;

    let r = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/pools/{}/swap", pool_id))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "token_in": "BTC",
                        "amount_in": "100"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let b = r.into_body().collect().await.unwrap().to_bytes();
    let j: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(j["reason"], "token_not_in_pool");
}

#[tokio::test]
async fn swap_pool_not_found() {
    let (_, json) = post_json(
        "/pools/pool-nope/swap",
        json!({ "token_in": "QXV", "amount_in": "100" }),
    )
    .await;
    assert_eq!(json["reason"], "pool_not_found");
}

#[tokio::test]
async fn swap_invalid_amount_in() {
    let router = app();
    let pool_id = create_pool(&router).await;

    let r = router
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/pools/{}/swap", pool_id))
                .header("content-type", "application/json")
                .body(Body::from(
                    json!({
                        "token_in": "QXV",
                        "amount_in": "-5"
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    let b = r.into_body().collect().await.unwrap().to_bytes();
    let j: Value = serde_json::from_slice(&b).unwrap();
    assert_eq!(j["reason"], "invalid_amount_in");
}
