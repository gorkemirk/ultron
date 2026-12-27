//! Live answers from the web without an API key: search results, news, exchange rates, weather,
//! and the text of a page.

use std::net::IpAddr;
use std::sync::OnceLock;
use std::time::Duration;

use serde_json::Value;
use ultron_core::chat::{Citation, MetricTile, ResultCard};
use ultron_core::text::fold_tr;

const BROWSER: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                       (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const MAX_PAGE_BYTES: usize = 4 * 1024 * 1024;
const MAX_PAGE_CHARS: usize = 24_000;

#[derive(Debug, Clone, Default)]
pub struct WebSearchOutput {
    pub markdown: String,
    pub citations: Vec<Citation>,
    pub cards: Vec<ResultCard>,
    pub spoken_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Hit {
    title: String,
    url: String,
    source: String,
    snippet: Option<String>,
    published: Option<String>,
}

fn client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let client = reqwest::Client::builder()
        .user_agent(BROWSER)
        .timeout(Duration::from_secs(9))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            // A public page must not lead to a device in the home network.
            if attempt.previous().len() > 8 || !is_public(attempt.url()) {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|error| error.to_string())?;
    Ok(CLIENT.get_or_init(|| client))
}

async fn get_text(url: &str) -> Result<String, String> {
    let response = client()?
        .get(url)
        .header("Accept-Language", "tr-TR,tr;q=0.9,en;q=0.7")
        .send()
        .await
        .map_err(|error| error.without_url().to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status()));
    }
    response
        .text()
        .await
        .map_err(|error| error.without_url().to_string())
}

async fn get_json(url: &str) -> Result<Value, String> {
    serde_json::from_str(&get_text(url).await?).map_err(|error| error.to_string())
}

fn with_query(base: &str, pairs: &[(&str, &str)]) -> Result<String, String> {
    url::Url::parse_with_params(base, pairs)
        .map(String::from)
        .map_err(|error| error.to_string())
}

/// What a question is about, so that only fitting sources are asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Topic {
    money: bool,
    news: bool,
    weather: bool,
}

fn topic_of(folded: &str) -> Topic {
    let words: Vec<&str> = folded.split(' ').collect();
    let has = |wanted: &[&str]| words.iter().any(|word| wanted.contains(word));
    let starts = |stems: &[&str]| {
        words
            .iter()
            .any(|word| stems.iter().any(|stem| word.starts_with(stem)))
    };
    let currency =
        starts(&["dolar", "euro", "avro", "sterlin", "doviz"]) || has(&["usd", "eur", "gbp"]);
    Topic {
        money: currency
            && (words.len() <= 3
                || has(&[
                    "kac", "ne", "kur", "kuru", "lira", "tl", "fiyati", "rate", "bugun", "try",
                ])),
        news: starts(&["haber", "manset", "gundem", "news", "headline"])
            || folded.contains("son dakika")
            || folded.contains("ne oldu"),
        weather: folded.contains("hava durumu")
            || folded.contains("hava nasil")
            || folded.contains("kac derece")
            || has(&["weather", "forecast"])
            || (has(&["hava", "havasi"]) && has(&["bugun", "yarin", "nasil", "yagmur"])),
    }
}

/// Searches and returns cards for the panel and a summary for the model.
pub async fn live_web_search(query: &str) -> Result<WebSearchOutput, String> {
    let query = query.trim();
    let topic = topic_of(&fold_tr(query));
    let (money, weather, news, pages) = tokio::join!(
        async {
            match topic.money {
                true => exchange_rates().await.map(Some),
                false => Ok(None),
            }
        },
        async {
            match topic.weather {
                true => weather(query).await.map(Some),
                false => Ok(None),
            }
        },
        google_news(query),
        duckduckgo(query),
    );

    let mut output = WebSearchOutput::default();
    let mut summary: Vec<String> = Vec::new();
    for facts in [money, weather] {
        match facts {
            Ok(Some(facts)) => {
                output.cards.push(facts.card);
                output.citations.push(facts.source);
                summary.push(facts.text);
            }
            Ok(None) => {}
            Err(error) => tracing::info!(%error, "a live source did not answer"),
        }
    }
    let news = news.unwrap_or_else(|error| {
        tracing::info!(%error, "news search failed");
        Vec::new()
    });
    let pages = pages.unwrap_or_else(|error| {
        tracing::info!(%error, "web search failed");
        Vec::new()
    });
    // A direct figure answers the question; a few pages are enough beside it.
    let room = if output.cards.is_empty() { 7 } else { 3 };
    let ranked: Vec<Hit> = if topic.news {
        news.into_iter().take(6).chain(pages).collect()
    } else {
        pages.into_iter().take(5).chain(news).collect()
    };
    for (index, hit) in ranked.into_iter().take(room).enumerate() {
        let about = hit
            .snippet
            .as_deref()
            .or(hit.published.as_deref())
            .unwrap_or_default();
        summary.push(format!(
            "{}. {} ({}) {about}\n   {}",
            index + 1,
            hit.title,
            hit.source,
            hit.url
        ));
        output.citations.push(Citation {
            title: hit.source.clone(),
            url: hit.url.clone(),
        });
        output.cards.push(ResultCard::Article {
            title: hit.title,
            url: hit.url,
            source: hit.source,
            snippet: hit.snippet,
            published: hit.published,
        });
    }
    if output.cards.is_empty() {
        return Err(format!("nothing was found on the web for `{query}`"));
    }
    output.markdown = query.to_owned();
    output.spoken_summary = summary.join("\n");
    Ok(output)
}

struct Facts {
    card: ResultCard,
    text: String,
    source: Citation,
}

async fn exchange_rates() -> Result<Facts, String> {
    let answer = get_json("https://open.er-api.com/v6/latest/USD").await?;
    let rate = |code: &str| answer["rates"][code].as_f64().filter(|rate| *rate > 0.0);
    let lira = rate("TRY").ok_or("the rate of the lira is missing")?;
    let mut items = Vec::new();
    let mut spoken = Vec::new();
    for (code, name, per_dollar) in [
        ("USD", "dolar", Some(1.0)),
        ("EUR", "euro", rate("EUR")),
        ("GBP", "sterlin", rate("GBP")),
    ] {
        let Some(per_dollar) = per_dollar else {
            continue;
        };
        let value = lira / per_dollar;
        spoken.push(format!("1 {name} = {value:.2} TL"));
        items.push(MetricTile {
            label: format!("{code} / TRY"),
            value: format!("{value:.2}"),
            unit: Some("₺".to_owned()),
        });
    }
    let updated = answer["time_last_update_utc"]
        .as_str()
        .map(|text| text.trim_end_matches(" +0000").to_owned());
    Ok(Facts {
        text: format!(
            "Döviz kurları (günlük, {}): {}",
            updated.as_deref().unwrap_or("bugün"),
            spoken.join(", ")
        ),
        card: ResultCard::Metrics {
            title: "Döviz kurları".to_owned(),
            subtitle: updated,
            items,
        },
        source: Citation {
            title: "ExchangeRate-API".to_owned(),
            url: "https://www.exchangerate-api.com".to_owned(),
        },
    })
}

/// The place name in a question about the weather: what is left without the usual words, and
/// without the Turkish endings of "in".
fn place_in(query: &str) -> Option<String> {
    const COMMON: &[&str] = &[
        "hava",
        "havasi",
        "durumu",
        "nasil",
        "bugun",
        "yarin",
        "kac",
        "derece",
        "su",
        "an",
        "simdi",
        "bu",
        "hafta",
        "sonu",
        "haftasonu",
        "icin",
        "the",
        "weather",
        "forecast",
        "in",
        "today",
        "tomorrow",
        "for",
        "is",
        "what",
        "how",
        "olacak",
        "yagmur",
        "var",
        "mi",
        "yagacak",
        "sicaklik",
        "da",
        "de",
        "ta",
        "te",
        "deki",
        "daki",
    ];
    let words: Vec<String> = query
        .split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '’' || c == '-'))
        .filter_map(|word| {
            let name = word.split(['\'', '’']).next().unwrap_or_default();
            let folded = fold_tr(name);
            (!folded.is_empty() && !COMMON.contains(&folded.as_str())).then(|| name.to_owned())
        })
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

async fn find_place(name: &str) -> Result<Option<Value>, String> {
    let url = with_query(
        "https://geocoding-api.open-meteo.com/v1/search",
        &[("name", name), ("count", "1"), ("language", "tr")],
    )?;
    let mut answer = get_json(&url).await?;
    Ok(answer["results"]
        .get_mut(0)
        .map(Value::take)
        .filter(|place| place["latitude"].is_number()))
}

async fn weather(query: &str) -> Result<Facts, String> {
    let name = place_in(query).ok_or("no place was named")?;
    let mut place = find_place(&name).await?;
    // "istanbulda", "ankarada" without an apostrophe.
    if place.is_none()
        && let Some(stem) = ["da", "de", "ta", "te"]
            .iter()
            .find_map(|ending| name.strip_suffix(ending))
    {
        place = find_place(stem).await?;
    }
    let place = place.ok_or("the place is not known")?;
    let label = place["name"].as_str().unwrap_or(&name).to_owned();
    let url = with_query(
        "https://api.open-meteo.com/v1/forecast",
        &[
            ("latitude", &place["latitude"].to_string()),
            ("longitude", &place["longitude"].to_string()),
            (
                "current",
                "temperature_2m,apparent_temperature,weather_code,wind_speed_10m",
            ),
            (
                "daily",
                "weather_code,temperature_2m_max,temperature_2m_min,precipitation_probability_max",
            ),
            ("forecast_days", "3"),
            ("timezone", "auto"),
        ],
    )?;
    weather_facts(&label, &get_json(&url).await?)
}

fn weather_facts(place: &str, answer: &Value) -> Result<Facts, String> {
    let now = &answer["current"];
    let degrees = |value: &Value| value.as_f64().map(|number| format!("{number:.0}"));
    let temperature = degrees(&now["temperature_2m"]).ok_or("the temperature is missing")?;
    let sky = sky(now["weather_code"].as_i64().unwrap_or(-1));
    let mut text = format!("{place}: şu an {temperature}°C, {sky}");
    if let Some(feels) = degrees(&now["apparent_temperature"]) {
        text.push_str(&format!(", hissedilen {feels}°C"));
    }
    if let Some(wind) = degrees(&now["wind_speed_10m"]) {
        text.push_str(&format!(", rüzgâr {wind} km/s"));
    }
    let mut items = vec![MetricTile {
        label: format!("Şu an · {sky}"),
        value: temperature,
        unit: Some("°C".to_owned()),
    }];
    let daily = &answer["daily"];
    for (index, day) in ["Bugün", "Yarın", "Öbür gün"].into_iter().enumerate() {
        let (Some(low), Some(high)) = (
            degrees(&daily["temperature_2m_min"][index]),
            degrees(&daily["temperature_2m_max"][index]),
        ) else {
            continue;
        };
        let rain = degrees(&daily["precipitation_probability_max"][index]);
        let rain = rain.map_or_else(String::new, |rain| format!(", yağış ihtimali %{rain}"));
        let sky = self::sky(daily["weather_code"][index].as_i64().unwrap_or(-1));
        text.push_str(&format!(". {day}: {low}–{high}°C, {sky}{rain}"));
        items.push(MetricTile {
            label: format!("{day} · {sky}"),
            value: format!("{low}–{high}"),
            unit: Some("°C".to_owned()),
        });
    }
    Ok(Facts {
        card: ResultCard::Metrics {
            title: format!("{place} hava durumu"),
            subtitle: now["time"].as_str().map(|time| time.replace('T', " ")),
            items,
        },
        text,
        source: Citation {
            title: "Open-Meteo".to_owned(),
            url: "https://open-meteo.com".to_owned(),
        },
    })
}

/// WMO weather codes.
fn sky(code: i64) -> &'static str {
    match code {
        0 => "açık",
        1 | 2 => "az bulutlu",
        3 => "kapalı",
        45 | 48 => "sisli",
        51..=57 => "çiseleme",
        61..=67 | 80..=82 => "yağmurlu",
        71..=77 | 85 | 86 => "karlı",
        95..=99 => "fırtınalı",
        _ => "bilinmiyor",
    }
}

async fn google_news(query: &str) -> Result<Vec<Hit>, String> {
    const REGION: [(&str, &str); 3] = [("hl", "tr"), ("gl", "TR"), ("ceid", "TR:tr")];
    let folded = fold_tr(query);
    // "günün haberleri", "manşetler": the front page, not a search for these words.
    let front_page = folded.split(' ').all(|word| {
        [
            "haber", "manset", "gundem", "bugun", "gunun", "son", "dakika", "guncel", "turkiye",
            "ne", "var", "neler", "oldu",
        ]
        .iter()
        .any(|stem| word.starts_with(stem))
    });
    let url = if front_page {
        with_query("https://news.google.com/rss", &REGION)?
    } else {
        let mut pairs = vec![("q", query)];
        pairs.extend(REGION);
        with_query("https://news.google.com/rss/search", &pairs)?
    };
    Ok(parse_news(&get_text(&url).await?))
}

fn parse_news(xml: &str) -> Vec<Hit> {
    xml.split("<item>")
        .skip(1)
        .filter_map(|item| {
            let item = item.split("</item>").next()?;
            let tag = |name: &str| xml_tag(item, name).map(|text| decode_entities(&text));
            let source = tag("source").unwrap_or_else(|| "Google Haberler".to_owned());
            let title = tag("title")?;
            let title = title
                .strip_suffix(&format!(" - {source}"))
                .unwrap_or(&title)
                .trim()
                .to_owned();
            let url = tag("link")?.trim().to_owned();
            (!title.is_empty() && url.starts_with("http")).then(|| Hit {
                title,
                url,
                source: source.trim().to_owned(),
                snippet: None,
                published: tag("pubDate").and_then(|date| short_date(&date)),
            })
        })
        .collect()
}

/// `Sat, 26 Dec 2026 18:30:00 GMT` → `26 Dec 18:30 GMT`.
fn short_date(date: &str) -> Option<String> {
    let parts: Vec<&str> = date.split_whitespace().collect();
    let [_, day, month, _, time, zone] = parts[..] else {
        return None;
    };
    Some(format!("{day} {month} {} {zone}", time.get(..5)?))
}

fn xml_tag(block: &str, tag: &str) -> Option<String> {
    let start = block.find(&format!("<{tag}"))?;
    let rest = &block[start..];
    let rest = &rest[rest.find('>')? + 1..];
    let text = rest[..rest.find(&format!("</{tag}>"))?].trim();
    Some(
        text.strip_prefix("<![CDATA[")
            .and_then(|text| text.strip_suffix("]]>"))
            .unwrap_or(text)
            .to_owned(),
    )
}

async fn duckduckgo(query: &str) -> Result<Vec<Hit>, String> {
    let url = with_query(
        "https://html.duckduckgo.com/html/",
        &[("q", query), ("kl", "tr-tr")],
    )?;
    Ok(parse_duckduckgo(&get_text(&url).await?))
}

fn parse_duckduckgo(html: &str) -> Vec<Hit> {
    html.split("class=\"result__a\"")
        .skip(1)
        .filter_map(|part| {
            let href = part.split_once("href=\"")?.1;
            let (href, rest) = href.split_once('"')?;
            let url = real_address(&decode_entities(href))?;
            let title = rest.split_once('>')?.1.split("</a>").next()?;
            let snippet = part.split_once("result__snippet").and_then(|(_, rest)| {
                let text = rest.split_once('>')?.1;
                let text = text.split("</a>").next()?.split("</div>").next()?;
                let text = plain_text(text);
                (!text.is_empty()).then_some(text)
            });
            let title = plain_text(title);
            (!title.is_empty()).then(|| Hit {
                title,
                source: host_of(&url),
                url,
                snippet,
                published: None,
            })
        })
        .collect()
}

/// The page behind DuckDuckGo's redirect. Advertisements lead elsewhere and are dropped.
fn real_address(href: &str) -> Option<String> {
    let full = match href.strip_prefix("//") {
        Some(rest) => format!("https://{rest}"),
        None => href.to_owned(),
    };
    let parsed = url::Url::parse(&full).ok()?;
    let target = parsed
        .query_pairs()
        .find(|(key, _)| key == "uddg")
        .map(|(_, value)| value.into_owned());
    let own = parsed
        .host_str()
        .is_some_and(|host| host.ends_with("duckduckgo.com"));
    match target {
        Some(target) if !target.contains("duckduckgo.com/y.js") => {
            target.starts_with("http").then_some(target)
        }
        Some(_) => None,
        None => (!own && full.starts_with("http")).then_some(full),
    }
}

fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .map_or_else(
            || "Web".to_owned(),
            |host| host.strip_prefix("www.").unwrap_or(&host).to_owned(),
        )
}

/// Whether an address is on the public internet. Routers, printers and services on this PC
/// trust whoever reaches them, so a model does not get to.
fn is_public(url: &url::Url) -> bool {
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    match url.host() {
        Some(url::Host::Ipv4(ip)) => is_public_ip(IpAddr::V4(ip)),
        Some(url::Host::Ipv6(ip)) => is_public_ip(IpAddr::V6(ip)),
        Some(url::Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_lowercase();
            name.contains('.')
                && ![
                    ".local",
                    ".localhost",
                    ".lan",
                    ".internal",
                    ".home",
                    ".home.arpa",
                ]
                .iter()
                .any(|ending| name.ends_with(ending))
        }
        None => false,
    }
}

fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || ip.is_multicast()
                || (a == 100 && (64..128).contains(&b)))
        }
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(ip) => is_public_ip(IpAddr::V4(ip)),
            // fc00::/7 is private, fe80::/10 is the local link.
            None => {
                let first = ip.segments()[0];
                !(ip.is_loopback()
                    || ip.is_unspecified()
                    || ip.is_multicast()
                    || first & 0xfe00 == 0xfc00
                    || first & 0xffc0 == 0xfe80)
            }
        },
    }
}

/// The readable text of a public web page.
pub async fn read_page(address: &str) -> Result<String, String> {
    let address = crate::apps::web_address(address)
        .ok_or_else(|| format!("`{address}` is not a web address"))?;
    let url = url::Url::parse(&address).map_err(|error| error.to_string())?;
    if !is_public(&url) {
        return Err("only pages on the public internet can be read".to_owned());
    }
    // A public name can still point into the home network.
    let host = url
        .host_str()
        .unwrap_or_default()
        .trim_matches(['[', ']'])
        .to_owned();
    let port = url.port_or_known_default().unwrap_or(443);
    let mut addresses = tokio::net::lookup_host((host.as_str(), port))
        .await
        .map_err(|_| format!("`{host}` was not found"))?;
    if addresses.any(|address| !is_public_ip(address.ip())) {
        return Err("only pages on the public internet can be read".to_owned());
    }

    let mut response = client()?
        .get(url)
        .header("Accept-Language", "tr-TR,tr;q=0.9,en;q=0.7")
        .send()
        .await
        .map_err(|error| format!("the page did not load: {}", error.without_url()))?;
    if !response.status().is_success() {
        return Err(format!("the page answered with HTTP {}", response.status()));
    }
    let kind = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("text/html")
        .to_lowercase();
    if !["text/", "json", "xml"]
        .iter()
        .any(|part| kind.contains(part))
    {
        return Err(format!("this is not a page with text ({kind})"));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| error.without_url().to_string())?
    {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > MAX_PAGE_BYTES {
            break;
        }
    }
    let raw = String::from_utf8_lossy(&bytes);
    let text = if kind.contains("html") {
        page_text(&raw)
    } else {
        raw.into_owned()
    };
    if text.trim().is_empty() {
        return Err(
            "the page has no text of its own; open it with open_url and look at the screen"
                .to_owned(),
        );
    }
    let mut cut: String = text.chars().take(MAX_PAGE_CHARS).collect();
    if cut.len() < text.len() {
        cut.push_str("\n… (cut)");
    }
    Ok(format!("{address}\n\n{cut}"))
}

/// The text of an HTML page, a line per block, without scripts, menus and other furniture.
fn page_text(html: &str) -> String {
    const SKIPPED: &[&str] = &[
        "script", "style", "noscript", "svg", "template", "iframe", "nav", "footer", "form",
        "select",
    ];
    const INLINE: &[&str] = &[
        "a", "b", "i", "em", "strong", "span", "code", "small", "sup", "sub", "u", "mark", "abbr",
        "time", "font", "img", "wbr",
    ];
    let mut out = String::new();
    let mut rest = html;
    while let Some(start) = rest.find('<') {
        out.push_str(&collapse(&rest[..start]));
        rest = &rest[start..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.split_once("-->").map_or("", |(_, after)| after);
            continue;
        }
        let Some(end) = rest.find('>') else { break };
        let tag = &rest[1..end];
        rest = &rest[end + 1..];
        let name: String = tag
            .trim_start_matches('/')
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase();
        if SKIPPED.contains(&name.as_str()) && !tag.starts_with('/') && !tag.ends_with('/') {
            rest = after_closing(rest, &name);
            out.push('\n');
        } else if name == "td" || name == "th" {
            if !tag.starts_with('/') {
                out.push_str(" | ");
            }
        } else if name == "li" && !tag.starts_with('/') {
            out.push_str("\n- ");
        } else if !INLINE.contains(&name.as_str()) {
            out.push('\n');
        }
    }
    out.push_str(&collapse(rest));
    let mut lines: Vec<String> = Vec::new();
    for line in decode_entities(&out).lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        let empty = line.trim_matches(['-', '|', ' ']).is_empty();
        if !empty && lines.last() != Some(&line) {
            lines.push(line);
        }
    }
    lines.join("\n")
}

/// Line breaks inside a text are spaces in HTML.
fn collapse(text: &str) -> String {
    text.replace(['\n', '\r', '\t'], " ")
}

fn after_closing<'a>(html: &'a str, name: &str) -> &'a str {
    let closing = format!("</{name}");
    let bytes = html.as_bytes();
    let found = (0..bytes.len().saturating_sub(closing.len()))
        .find(|at| bytes[*at..*at + closing.len()].eq_ignore_ascii_case(closing.as_bytes()));
    match found {
        // `at` is the position of `<`, so this cuts at a character boundary.
        Some(at) => html[at..].split_once('>').map_or("", |(_, after)| after),
        None => "",
    }
}

fn plain_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for symbol in html.chars() {
        match symbol {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(symbol),
            _ => {}
        }
    }
    decode_entities(&out)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let end = rest.char_indices().take(12).find(|(_, c)| *c == ';');
        let symbol = end.and_then(|(end, _)| entity(&rest[1..end]).map(|symbol| (end, symbol)));
        match symbol {
            Some((end, symbol)) => {
                out.push(symbol);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return char::from_u32(code);
    }
    Some(match name {
        "amp" => '&',
        "quot" => '"',
        "apos" => '\'',
        "lt" => '<',
        "gt" => '>',
        "nbsp" => ' ',
        "hellip" => '…',
        "ndash" => '–',
        "mdash" => '—',
        "lsquo" => '‘',
        "rsquo" => '’',
        "ldquo" => '“',
        "rdquo" => '”',
        "laquo" => '«',
        "raquo" => '»',
        "bull" => '•',
        "middot" => '·',
        "deg" => '°',
        "euro" => '€',
        "copy" => '©',
        "uuml" => 'ü',
        "Uuml" => 'Ü',
        "ouml" => 'ö',
        "Ouml" => 'Ö',
        "ccedil" => 'ç',
        "Ccedil" => 'Ç',
        "acirc" => 'â',
        "icirc" => 'î',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_the_news_feed() {
        let xml = r#"<rss><channel><item>
            <title>Trabzonspor &amp; transfer gelişmesi - SporX</title>
            <link>https://news.google.com/rss/articles/abc</link>
            <pubDate>Sat, 26 Dec 2026 18:00:00 GMT</pubDate>
            <source url="https://example.com">SporX</source>
        </item></channel></rss>"#;
        assert_eq!(
            parse_news(xml),
            [Hit {
                title: "Trabzonspor & transfer gelişmesi".into(),
                url: "https://news.google.com/rss/articles/abc".into(),
                source: "SporX".into(),
                snippet: None,
                published: Some("26 Dec 18:00 GMT".into()),
            }]
        );
    }

    #[test]
    fn reads_search_results_without_the_advertisements() {
        let html = r#"
            <a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fduckduckgo.com%2Fy.js%3Fad&amp;rut=1">Reklam</a>
            <a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fwww.rust%2Dlang.org%2F&amp;rut=2">Rust <b>dili</b></a>
            <a class="result__snippet" href="x">H&#x131;zl&#305; ve <b>g&uuml;venli</b></a>"#;
        let hits = parse_duckduckgo(html);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Rust dili");
        assert_eq!(hits[0].url, "https://www.rust-lang.org/");
        assert_eq!(hits[0].source, "rust-lang.org");
        assert_eq!(hits[0].snippet.as_deref(), Some("Hızlı ve güvenli"));
    }

    #[test]
    fn recognises_what_a_question_is_about() {
        let topic = |text: &str| topic_of(&fold_tr(text));
        assert!(topic("Dolar ne kadar?").money);
        assert!(topic("euro kaç tl").money);
        assert!(!topic("Windows kurulumu nasıl yapılır").money);
        assert!(!topic("euro bölgesi ülkeleri hangileri ve tarihçesi").money);
        assert!(topic("İstanbul'da hava nasıl").weather);
        assert!(topic("yarın Ankara hava durumu").weather);
        assert!(!topic("hava kompresörü fiyatları").weather);
        assert!(topic("son dakika haberleri").news);
        assert!(!topic("en yakın yıldız kaç ışık yılı").news);
    }

    #[test]
    fn finds_the_place_in_a_weather_question() {
        assert_eq!(
            place_in("İstanbul'da hava nasıl?").as_deref(),
            Some("İstanbul")
        );
        assert_eq!(
            place_in("yarın Yeni Şehir hava durumu").as_deref(),
            Some("Yeni Şehir")
        );
        assert_eq!(place_in("bugün hava nasıl"), None);
    }

    #[test]
    fn describes_the_weather() {
        let facts = weather_facts(
            "İzmir",
            &json!({
                "current": { "temperature_2m": 12.6, "apparent_temperature": 10.1,
                             "weather_code": 61, "wind_speed_10m": 14.0, "time": "2026-12-27T15:00" },
                "daily": { "weather_code": [61, 3], "temperature_2m_min": [8.2, 7.0],
                           "temperature_2m_max": [14.0, 13.4],
                           "precipitation_probability_max": [80, null] },
            }),
        )
        .unwrap();
        assert!(
            facts.text.contains("şu an 13°C, yağmurlu"),
            "{}",
            facts.text
        );
        assert!(
            facts
                .text
                .contains("Bugün: 8–14°C, yağmurlu, yağış ihtimali %80")
        );
        assert!(facts.text.contains("Yarın: 7–13°C, kapalı"));
    }

    #[test]
    fn takes_the_text_out_of_a_page() {
        let html = "<html><head><title>Başlık</title><style>p{}</style></head><body>\
            <nav><a>Menü</a></nav><h1>Merhaba\n dünya</h1><!-- gizli > --><SCRIPT>if(a<b){}</SCRIPT>\
            <p>Bir <b>kalın</b> söz &amp; daha.</p><ul><li>elma</li><li>armut</li></ul>\
            <table><tr><td>1</td><td>2</td></tr></table></body></html>";
        assert_eq!(
            page_text(html),
            "Başlık\nMerhaba dünya\nBir kalın söz & daha.\n- elma\n- armut\n| 1 | 2"
        );
    }

    #[test]
    fn the_home_network_is_not_the_web() {
        let public = |text: &str| is_public(&url::Url::parse(text).unwrap());
        assert!(public("https://www.example.com/a"));
        assert!(public("http://8.8.8.8/"));
        for private in [
            "http://192.168.1.1/",
            "http://localhost:3000/",
            "http://127.0.0.1/",
            "http://10.0.0.5/",
            "http://router.lan/",
            "http://nas/",
            "http://[::1]/",
            "http://[::ffff:192.168.1.1]/",
            "http://2130706433/",
            "http://169.254.169.254/",
            "ftp://example.com/",
        ] {
            assert!(!public(private), "{private}");
        }
    }
}
