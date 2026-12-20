# qxv-dex

Decentralized exchange for **QXV — Quantum X Vault**: orderbook + AMM + MEV commit-reveal protection.

> Stage 0: axum HTTP service with in-memory store + validation + tests. Stage 2: PostgreSQL, on-chain settlement via QC20, QRNG routing, real MEV commit-reveal.

## Status

🟡 **Stage 0 (Foundation).** Validated endpoints + in-memory store. On-chain settlement, PostgreSQL, QRNG routing — Stage 2+.

## Endpoints

| Method | Path | Purpose |
|--------|------|---------|
| GET | `/health` | Service health |
| POST | `/orders` | Commit order (MEV protection) |
| POST | `/orders/{id}/reveal` | Reveal order -> opens in orderbook |
| DELETE | `/orders/{id}` | Cancel order (owner only) |
| GET | `/orderbook/{*pair}` | Open orders for pair |
| GET | `/pools` | List AMM pools |
| POST | `/pools` | Create AMM pool |
| POST | `/pools/{id}/swap` | Swap via AMM pool |

## MEV protection — commit-reveal

1. **Commit:** `POST /orders` with `{user, pair, side, price, amount, nonce}`. Returns `commitment = sha3_256("order:user:pair:side:price:amount:nonce")`. Order is hidden in state `committed`.
2. **Reveal:** `POST /orders/{id}/reveal` with same fields + nonce. Server recomputes commitment; if match -> order opens in orderbook (`open`).
3. **Orderbook:** `GET /orderbook/{*pair}` shows only `open` orders. Committed orders are invisible.

**Why:** front-running requires seeing the order before it lands. Commit hides it; reveal can only happen once the commitment is on record.

## AMM

Constant product: `x * y = k` with fee 30 bps (0.3%).

- **Create pool:** `POST /pools` with `{token_a, token_b, reserve_a, reserve_b}`. Same pair (in either order) cannot be created twice.
- **Swap:** `POST /pools/{id}/swap` with `{token_in, amount_in}`. `amount_out = (amount_in * (1 - 0.003) * reserve_out) / (reserve_in + amount_in * (1 - 0.003))`. Reserves update atomically.

**Assets:** QXV, wQXV, QC20, BTC, ETH, USDT.
**Pairs:** QXV/USD, QXV/EUR, QXV/RUB, QXV/KZT, QXV/AED, QXV/BTC, QXV/ETH.

## Quick start

~~~bash
cargo build
BIND_ADDR=0.0.0.0:8086 cargo run
cargo test
~~~

## Tests

**21 tests passed:**

- `health_returns_ok`
- Orders: `order_commit_valid`, `order_commit_invalid_user`, `order_commit_unsupported_pair`, `order_commit_invalid_side`, `order_commit_invalid_price`, `order_commit_empty_nonce`
- Reveal: `reveal_wrong_nonce_rejected`, `reveal_correct_nonce_opens_order`, `committed_order_not_visible_in_orderbook`, `orderbook_unsupported_pair`, `cancel_order_not_owner_rejected`
- Pools: `pool_create_valid`, `pool_create_same_token_rejected`, `pool_create_zero_reserve_rejected`, `pool_create_unsupported_token`, `pools_list_empty`
- Swaps: `swap_valid_qxv_to_usdt`, `swap_invalid_token_in_rejected`, `swap_pool_not_found`, `swap_invalid_amount_in`

## Architecture

See [qxv-docs/docs/22-dex.md](https://github.com/QXVault/qxv-docs/blob/main/docs/22-dex.md).

**Stage 2+ roadmap:**

- **PostgreSQL** — persistent orders, pools, trades
- **On-chain settlement** — settle via `qxv-contracts/QC20.sol` + PQC signatures
- **QRNG routing** — swap routing via `qxv-qrng-oracle` (unpredictable)
- **Matching engine** — limit/market matching, partial fills
- **Farming** — LP tokens, rewards in QXV
- **MEV:** full commit-reveal with epoch windows and slashing

## Related

- [`qxv-docs/docs/22-dex.md`](https://github.com/QXVault/qxv-docs/blob/main/docs/22-dex.md)
- [`qxv-exchange`](https://github.com/QXVault/qxv-exchange) — CEX
- [`qxv-p2p`](https://github.com/QXVault/qxv-p2p) — P2P
- [`qxv-contracts`](https://github.com/QXVault/qxv-contracts) — QC20, escrows

## License

MIT (to be added at testnet stage).
