//! 单 URL 传输层探测。

#[tokio::main]
async fn main() {
    let url = match std::env::args().nth(1) {
        Some(url) => url,
        None => {
            println!("usage: probe_asset <url>");
            return;
        }
    };

    let transport = launcher_net::ReqwestTransport::new();
    let started = std::time::Instant::now();
    match tokio::time::timeout(
        std::time::Duration::from_secs(30),
        launcher_net::collect_bytes(&transport, &url),
    )
    .await
    {
        Ok(Ok(bytes)) => println!("OK bytes={} elapsed={:?}", bytes.len(), started.elapsed()),
        Ok(Err(error)) => println!("ERR {error} elapsed={:?}", started.elapsed()),
        Err(_) => println!("TIMEOUT elapsed={:?}", started.elapsed()),
    }
}
