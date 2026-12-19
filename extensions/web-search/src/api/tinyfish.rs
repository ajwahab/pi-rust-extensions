//! TinyFish `GET https://api.search.tinyfish.ai` and `POST https://api.fetch.tinyfish.ai`.
//! Docs: https://docs.tinyfish.ai/api-reference/search-the-web.md, https://docs.tinyfish.ai/tinyfetch/api/fetch.md

use anyhow::Result;
use serde::Deserialize;
use serde_json::json;

use super::{Endpoint, Found};
use crate::http::Call;
use crate::pages::{Hit, Page};

#[derive(Deserialize, Default)]
#[serde(default)]
struct SearchResponse {
    results: Vec<SearchHit>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct SearchHit {
    title: Option<String>,
    url: Option<String>,
    snippet: Option<String>,
    date: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct FetchResponse {
    results: Vec<FetchedPage>,
    errors: Vec<FetchError>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct FetchedPage {
    url: String,
    title: Option<String>,
    text: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct FetchError {
    url: String,
    error: Option<String>,
    status: Option<u16>,
}

pub async fn search(call: &Call, endpoint: &Endpoint, query: &str) -> Result<Found> {
    let request = call
        .client
        .get(&endpoint.base_url)
        .query(&[("query", query)])
        .header("accept", "application/json")
        .header("x-api-key", &endpoint.key);
    let data: SearchResponse = call.json(request, "TinyFish").await?;
    // TinyFish has no limit parameter; one page yields about ten results.
    let limit = endpoint.max_results.min(10) as usize;
    let hits = data
        .results
        .into_iter()
        .filter_map(|r| {
            Some(Hit {
                url: r.url?,
                title: r.title,
                content: r.snippet,
                published: r.date,
            })
        })
        .take(limit)
        .collect();
    Ok(Found { hits, answer: None })
}

pub async fn fetch(call: &Call, endpoint: &Endpoint, urls: &[String]) -> Result<Vec<Page>> {
    let fetch_url = super::sibling_url(&endpoint.base_url, "search", "fetch");
    let mut pages = Vec::with_capacity(urls.len());
    for chunk in urls.chunks(10) {
        let body = json!({ "urls": chunk, "format": "markdown" });
        let request = call
            .client
            .post(&fetch_url)
            .header("x-api-key", &endpoint.key)
            .json(&body);
        let data: FetchResponse = call.json(request, "TinyFish").await?;
        for url in chunk {
            if let Some(err) = data.errors.iter().find(|e| &e.url == url) {
                let message = match (&err.error, err.status) {
                    (Some(code), Some(status)) => format!("{code} ({status})"),
                    (Some(code), None) => code.clone(),
                    (None, Some(status)) => format!("HTTP {status}"),
                    (None, None) => "failed".to_owned(),
                };
                pages.push(Page::failed(url, message));
                continue;
            }
            match data.results.iter().find(|r| &r.url == url) {
                Some(r) => pages.push(Page {
                    url: url.clone(),
                    title: r.title.clone(),
                    content: r.text.clone(),
                    error: None,
                }),
                None => pages.push(Page::failed(url, "not returned")),
            }
        }
    }
    Ok(pages)
}
