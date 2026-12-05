use std::env;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::net::TcpStream;
use std::thread;
use std::time::{Duration, Instant};

fn connect_with_retry(addr: &str) -> TcpStream {
    let clean = addr.strip_prefix("tcp://").unwrap_or(addr);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match TcpStream::connect(clean) {
            Ok(stream) => {
                let _ = stream.set_nodelay(true);
                return stream;
            }
            Err(err) => {
                if Instant::now() >= deadline {
                    panic!("clock-fixed failed to connect to {clean}: {err}");
                }
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

fn main() {
    let addr = env::var("RIG_ADDR").unwrap_or_else(|_| "127.0.0.1:7700".to_string());
    let module = env::var("RIG_MODULE").unwrap_or_else(|_| "clock-fixed".to_string());

    let stream = connect_with_retry(&addr);
    let read_stream = stream.try_clone().expect("failed to clone TCP stream");
    thread::spawn(move || {
        let mut reader = BufReader::new(read_stream);
        let mut line = String::new();
        while let Ok(n) = reader.read_line(&mut line) {
            if n == 0 {
                break;
            }
            line.clear();
        }
    });

    let mut writer = BufWriter::new(stream);
    let hello = format!(
        "{{\"op\":\"hello\",\"module\":\"{}\",\"version\":\"0.1.0\",\"sub\":[]}}\n",
        module
    );
    if writer.write_all(hello.as_bytes()).is_err() || writer.flush().is_err() {
        return;
    }

    let step = Duration::from_nanos(16_666_667);
    let dt = 1.0_f64 / 60.0_f64;
    let mut tick: u64 = 0;
    let mut next_tick = Instant::now() + step;

    loop {
        let now = Instant::now();
        if next_tick > now {
            thread::sleep(next_tick - now);
        } else if now.duration_since(next_tick) > Duration::from_millis(200) {
            next_tick = now;
        }
        next_tick += step;

        tick += 1;
        let msg = format!(
            "{{\"op\":\"emit\",\"topic\":\"sys.tick\",\"payload\":{{\"tick\":{tick},\"dt\":{dt:.10}}}}}\n"
        );
        if writer.write_all(msg.as_bytes()).is_err() || writer.flush().is_err() {
            break;
        }
    }
}
