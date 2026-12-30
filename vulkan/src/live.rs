//! Live weather for Manila from Open-Meteo, fetched on a background thread over plain HTTP.
use rungo_core::sim::{Observation, Weather};
use std::{io::{Read, Write}, net::{TcpStream, ToSocketAddrs}, sync::{Arc, Mutex}, time::Duration};

const HOST: &str = "api.open-meteo.com";
const PATH: &str = "/v1/forecast?latitude=14.5995&longitude=120.9842&current=temperature_2m,relative_humidity_2m,precipitation,\
weather_code,cloud_cover,cloud_cover_low,cloud_cover_high,wind_speed_10m,visibility";

#[derive(Default)]
enum State { #[default] Idle, Loading, Ready(Weather, String), Failed }

#[derive(Default)]
pub struct Live { state: Arc<Mutex<State>> }

fn get() -> Option<(Weather, String)> {
    let limit = Duration::from_secs(8);
    let addr = (HOST, 80).to_socket_addrs().ok()?.next()?;
    let mut s = TcpStream::connect_timeout(&addr, limit).ok()?;
    s.set_read_timeout(Some(limit)).ok()?;
    s.set_write_timeout(Some(limit)).ok()?;
    // HTTP/1.0: the body comes unchunked and the server closes when done
    write!(s, "GET {PATH} HTTP/1.0\r\nHost: {HOST}\r\nUser-Agent: RunGo\r\n\r\n").ok()?;
    let mut text = String::new();
    s.take(64 * 1024).read_to_string(&mut text).ok()?;
    let (head, body) = text.split_once("\r\n\r\n")?;
    if head.split_whitespace().nth(1) != Some("200") { return None; }
    let json: serde_json::Value = serde_json::from_str(body).ok()?;
    let c = &json["current"];
    let num = |k: &str| c[k].as_f64();
    let o = Observation { code: num("weather_code")? as u32, precipitation: num("precipitation")?, cloud: num("cloud_cover")?,
        cloud_low: num("cloud_cover_low")?, cloud_high: num("cloud_cover_high")?, wind_speed: num("wind_speed_10m")?,
        humidity: num("relative_humidity_2m")?, visibility: num("visibility") };
    let w = o.weather();
    let label = if w.storm > 0.5 { "STORM" } else if o.code == 45 || o.code == 48 { "FOG" } else if w.rain > 0.0 { "RAIN" }
        else if o.cloud > 85.0 { "OVERCAST" } else if o.cloud > 50.0 { "CLOUDY" } else if o.cloud > 15.0 { "FAIR" } else { "CLEAR" };
    Some((w, format!("MANILA {:.0}C {label}", num("temperature_2m")?)))
}

impl Live {
    pub fn fetch(&self) {
        {
            let mut s = self.state.lock().unwrap();
            if matches!(*s, State::Loading) { return; }
            *s = State::Loading;
        }
        let state = self.state.clone();
        std::thread::spawn(move || {
            let new = match get() { Some((w, note)) => State::Ready(w, note), None => State::Failed };
            *state.lock().unwrap() = new;
        });
    }
    pub fn weather(&self) -> Option<Weather> {
        match &*self.state.lock().unwrap() { State::Ready(w, _) => Some(*w), _ => None }
    }
    pub fn note(&self) -> String {
        match &*self.state.lock().unwrap() {
            State::Idle => String::new(),
            State::Loading => "LOADING WEATHER".into(),
            State::Ready(_, note) => note.clone(),
            State::Failed => "NO CONNECTION   SHOWING FAIR".into(),
        }
    }
}
