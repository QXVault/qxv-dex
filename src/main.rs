use qxv_dex::app;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "0.0.0.0:8086".to_string());
    let listener = TcpListener::bind(&addr).await?;
    println!("qxv-dex listening on {}", addr);
    axum::serve(listener, app()).await?;
    Ok(())
}
