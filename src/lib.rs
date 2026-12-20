//! QXV DEX — orderbook + AMM + MEV commit-reveal protection.
//!
//! Stage 0: axum HTTP service + in-memory store + validation + tests.
//! Stage 2: PostgreSQL, on-chain settlement via QC20, QRNG routing, real MEV.

use axum::{
    extract::{Path, State},
    routing::{delete, get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use sha3::{Digest, Sha3_256};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct AppState {
    pub inner: Arc<Mutex<DexState>>,
}

#[derive(Default)]
pub struct DexState {
    pub orders: HashMap<String, Order>,
    pub pools: HashMap<String, Pool>,
    pub next_order_id: u64,
    pub next_pool_id: u64,
}

#[derive(Clone, Serialize)]
pub struct Order {
    pub id: String,
    pub user: String,
    pub pair: String,
    pub side: String,
    pub price: String,
    pub amount: String,
    pub state: String, // "committed" | "open" | "cancelled"
    pub commitment: String,
}

#[derive(Clone, Serialize)]
pub struct Pool {
    pub id: String,
    pub token_a: String,
    pub token_b: String,
    pub reserve_a: String,
    pub reserve_b: String,
    pub fee_bps: u32,
}

const ASSETS: [&str; 6] = ["QXV", "wQXV", "QC20", "BTC", "ETH", "USDT"];
const PAIRS: [&str; 7] = [
    "QXV/USD", "QXV/EUR", "QXV/RUB", "QXV/KZT", "QXV/AED", "QXV/BTC", "QXV/ETH",
];
const FEE_BPS: u32 = 30; // 0.3%

pub fn app() -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/orders", post(post_order))
        .route("/orders/{id}/reveal", post(reveal_order))
        .route("/orders/{id}", delete(delete_order))
        .route("/orderbook/{*pair}", get(orderbook))
        .route("/pools", get(list_pools).post(create_pool))
        .route("/pools/{id}/swap", post(swap))
        .with_state(AppState::default())
}

#[derive(Serialize)]
struct HealthResponse {
    status: &'static str,
    version: &'static str,
}

async fn health() -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    })
}

// ---------- Orders (commit-reveal) ----------

#[derive(Deserialize)]
struct OrderRequest {
    user: String,
    pair: String,
    side: String,
    price: String,
    amount: String,
    nonce: String,
}

#[derive(Serialize)]
struct OrderResponse {
    status: &'static str,
    order_id: Option<String>,
    commitment: Option<String>,
    reason: Option<String>,
}

fn order_rejected(reason: &str) -> Json<OrderResponse> {
    Json(OrderResponse {
        status: "rejected",
        order_id: None,
        commitment: None,
        reason: Some(reason.to_string()),
    })
}

async fn post_order(
    State(state): State<AppState>,
    Json(req): Json<OrderRequest>,
) -> Json<OrderResponse> {
    if !req.user.starts_with('@') {
        return order_rejected("invalid_user");
    }
    if !PAIRS.contains(&req.pair.as_str()) {
        return order_rejected("unsupported_pair");
    }
    if req.side != "buy" && req.side != "sell" {
        return order_rejected("invalid_side");
    }
    if !req.price.parse::<f64>().is_ok_and(|v| v > 0.0) {
        return order_rejected("invalid_price");
    }
    if !req.amount.parse::<u128>().is_ok_and(|v| v > 0) {
        return order_rejected("invalid_amount");
    }
    if req.nonce.is_empty() {
        return order_rejected("empty_nonce");
    }

    let commitment = commit_hash(&req);
    let mut st = state.inner.lock().unwrap();
    st.next_order_id += 1;
    let id = format!("order-{}", st.next_order_id);
    st.orders.insert(
        id.clone(),
        Order {
            id: id.clone(),
            user: req.user,
            pair: req.pair,
            side: req.side,
            price: req.price,
            amount: req.amount,
            state: "committed".to_string(),
            commitment: commitment.clone(),
        },
    );
    Json(OrderResponse {
        status: "ok",
        order_id: Some(id),
        commitment: Some(commitment),
        reason: None,
    })
}

#[derive(Deserialize)]
struct RevealRequest {
    user: String,
    pair: String,
    side: String,
    price: String,
    amount: String,
    nonce: String,
}

#[derive(Serialize)]
struct RevealResponse {
    status: &'static str,
    order_id: String,
    reason: Option<String>,
}

async fn reveal_order(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<RevealRequest>,
) -> Json<RevealResponse> {
    let mut st = state.inner.lock().unwrap();
    let order = match st.orders.get(&id) {
        Some(o) => o.clone(),
        None => {
            return Json(RevealResponse {
                status: "not_found",
                order_id: id,
                reason: Some("order_not_found".to_string()),
            })
        }
    };
    if order.state != "committed" {
        return Json(RevealResponse {
            status: "rejected",
            order_id: id,
            reason: Some("wrong_state".to_string()),
        });
    }
    let expected = commit_hash_from_parts(
        &req.user,
        &req.pair,
        &req.side,
        &req.price,
        &req.amount,
        &req.nonce,
    );
    if expected != order.commitment {
        return Json(RevealResponse {
            status: "rejected",
            order_id: id,
            reason: Some("commitment_mismatch".to_string()),
        });
    }
    st.orders.get_mut(&id).unwrap().state = "open".to_string();
    Json(RevealResponse {
        status: "ok",
        order_id: id,
        reason: None,
    })
}

#[derive(Deserialize)]
struct CancelRequest {
    user: String,
}

#[derive(Serialize)]
struct CancelResponse {
    status: &'static str,
    order_id: String,
    reason: Option<String>,
}

async fn delete_order(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<CancelRequest>,
) -> Json<CancelResponse> {
    let mut st = state.inner.lock().unwrap();
    let order = match st.orders.get(&id) {
        Some(o) => o.clone(),
        None => {
            return Json(CancelResponse {
                status: "not_found",
                order_id: id,
                reason: Some("order_not_found".to_string()),
            })
        }
    };
    if order.user != req.user {
        return Json(CancelResponse {
            status: "rejected",
            order_id: id,
            reason: Some("not_owner".to_string()),
        });
    }
    if order.state == "cancelled" {
        return Json(CancelResponse {
            status: "rejected",
            order_id: id,
            reason: Some("already_cancelled".to_string()),
        });
    }
    st.orders.get_mut(&id).unwrap().state = "cancelled".to_string();
    Json(CancelResponse {
        status: "ok",
        order_id: id,
        reason: None,
    })
}

#[derive(Serialize)]
struct OrderbookResponse {
    status: &'static str,
    pair: String,
    orders: Vec<Order>,
}

async fn orderbook(
    State(state): State<AppState>,
    Path(pair): Path<String>,
) -> Json<OrderbookResponse> {
    if !PAIRS.contains(&pair.as_str()) {
        return Json(OrderbookResponse {
            status: "unsupported_pair",
            pair,
            orders: vec![],
        });
    }
    let st = state.inner.lock().unwrap();
    let orders: Vec<Order> = st
        .orders
        .values()
        .filter(|o| o.pair == pair && o.state == "open")
        .cloned()
        .collect();
    Json(OrderbookResponse {
        status: "ok",
        pair,
        orders,
    })
}

fn commit_hash(req: &OrderRequest) -> String {
    commit_hash_from_parts(
        &req.user,
        &req.pair,
        &req.side,
        &req.price,
        &req.amount,
        &req.nonce,
    )
}

fn commit_hash_from_parts(
    user: &str,
    pair: &str,
    side: &str,
    price: &str,
    amount: &str,
    nonce: &str,
) -> String {
    sha3_256_hex(&format!(
        "order:{}:{}:{}:{}:{}:{}",
        user, pair, side, price, amount, nonce
    ))
}

// ---------- AMM pools ----------

#[derive(Deserialize)]
struct PoolRequest {
    token_a: String,
    token_b: String,
    reserve_a: String,
    reserve_b: String,
}

#[derive(Serialize)]
struct PoolResponse {
    status: &'static str,
    pool_id: Option<String>,
    reason: Option<String>,
}

fn pool_rejected(reason: &str) -> Json<PoolResponse> {
    Json(PoolResponse {
        status: "rejected",
        pool_id: None,
        reason: Some(reason.to_string()),
    })
}

async fn create_pool(
    State(state): State<AppState>,
    Json(req): Json<PoolRequest>,
) -> Json<PoolResponse> {
    if !ASSETS.contains(&req.token_a.as_str()) {
        return pool_rejected("unsupported_token_a");
    }
    if !ASSETS.contains(&req.token_b.as_str()) {
        return pool_rejected("unsupported_token_b");
    }
    if req.token_a == req.token_b {
        return pool_rejected("same_token");
    }
    let ra: f64 = match req.reserve_a.parse() {
        Ok(v) if v > 0.0 => v,
        _ => return pool_rejected("invalid_reserve_a"),
    };
    let rb: f64 = match req.reserve_b.parse() {
        Ok(v) if v > 0.0 => v,
        _ => return pool_rejected("invalid_reserve_b"),
    };
    let _ = (ra, rb);

    let mut st = state.inner.lock().unwrap();
    // Prevent duplicate pools for same pair (both orders)
    let exists = st.pools.values().any(|p| {
        (p.token_a == req.token_a && p.token_b == req.token_b)
            || (p.token_a == req.token_b && p.token_b == req.token_a)
    });
    if exists {
        return pool_rejected("pool_exists");
    }
    st.next_pool_id += 1;
    let id = format!("pool-{}", st.next_pool_id);
    st.pools.insert(
        id.clone(),
        Pool {
            id: id.clone(),
            token_a: req.token_a,
            token_b: req.token_b,
            reserve_a: req.reserve_a,
            reserve_b: req.reserve_b,
            fee_bps: FEE_BPS,
        },
    );
    Json(PoolResponse {
        status: "ok",
        pool_id: Some(id),
        reason: None,
    })
}

#[derive(Serialize)]
struct PoolsListResponse {
    status: &'static str,
    pools: Vec<Pool>,
}

async fn list_pools(State(state): State<AppState>) -> Json<PoolsListResponse> {
    let st = state.inner.lock().unwrap();
    Json(PoolsListResponse {
        status: "ok",
        pools: st.pools.values().cloned().collect(),
    })
}

#[derive(Deserialize)]
struct SwapRequest {
    token_in: String,
    amount_in: String,
}

#[derive(Serialize)]
struct SwapResponse {
    status: &'static str,
    pool_id: String,
    amount_out: Option<String>,
    new_reserve_in: Option<String>,
    new_reserve_out: Option<String>,
    reason: Option<String>,
}

fn swap_rejected(pool_id: &str, reason: &str) -> Json<SwapResponse> {
    Json(SwapResponse {
        status: "rejected",
        pool_id: pool_id.to_string(),
        amount_out: None,
        new_reserve_in: None,
        new_reserve_out: None,
        reason: Some(reason.to_string()),
    })
}

async fn swap(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<SwapRequest>,
) -> Json<SwapResponse> {
    let amount_in: f64 = match req.amount_in.parse() {
        Ok(v) if v > 0.0 => v,
        _ => return swap_rejected(&id, "invalid_amount_in"),
    };
    let mut st = state.inner.lock().unwrap();
    let pool = match st.pools.get(&id).cloned() {
        Some(p) => p,
        None => return swap_rejected(&id, "pool_not_found"),
    };

    // Determine direction: token_in must match token_a or token_b
    let (reserve_in_str, reserve_out_str, in_is_a) = if req.token_in == pool.token_a {
        (pool.reserve_a.clone(), pool.reserve_b.clone(), true)
    } else if req.token_in == pool.token_b {
        (pool.reserve_b.clone(), pool.reserve_a.clone(), false)
    } else {
        return swap_rejected(&id, "token_not_in_pool");
    };

    let reserve_in: f64 = reserve_in_str.parse().unwrap();
    let reserve_out: f64 = reserve_out_str.parse().unwrap();

    // constant product with fee: amount_in_after_fee = amount_in * (1 - fee_bps/10000)
    let fee_mult = 1.0 - (pool.fee_bps as f64) / 10000.0;
    let amount_in_after_fee = amount_in * fee_mult;
    let amount_out = (amount_in_after_fee * reserve_out) / (reserve_in + amount_in_after_fee);

    let new_reserve_in = reserve_in + amount_in;
    let new_reserve_out = reserve_out - amount_out;

    let pool_mut = st.pools.get_mut(&id).unwrap();
    if in_is_a {
        pool_mut.reserve_a = format!("{:.6}", new_reserve_in);
        pool_mut.reserve_b = format!("{:.6}", new_reserve_out);
    } else {
        pool_mut.reserve_b = format!("{:.6}", new_reserve_in);
        pool_mut.reserve_a = format!("{:.6}", new_reserve_out);
    }

    Json(SwapResponse {
        status: "ok",
        pool_id: id,
        amount_out: Some(format!("{:.6}", amount_out)),
        new_reserve_in: Some(format!("{:.6}", new_reserve_in)),
        new_reserve_out: Some(format!("{:.6}", new_reserve_out)),
        reason: None,
    })
}

fn sha3_256_hex(input: &str) -> String {
    let mut hasher = Sha3_256::new();
    hasher.update(input.as_bytes());
    format!("0x{}", hex::encode(hasher.finalize()))
}
