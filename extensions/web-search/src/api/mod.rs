//! Search APIs with their own keys: Exa, Firecrawl, Brave, Tavily, and TinyFish.

mod brave;
mod exa;
mod firecrawl;
mod tavily;
mod tinyfish;

use anyhow::{Result, bail};

use crate::config::Api;
use crate::http::Call;
use crate::pages::{Page, add_pages, search_result, url_context_result};
use crate::results::StreamResult;

/// A configured API provider: base URL without a trailing slash, key, and result count.
#[derive(Debug, Clone)]
pub struct Endpoint {
    pub api: Api,
    pub base_url: String,
    pub key: String,
    pub max_results: u32,
}

#[derive(Debug, Default)]
pub struct Found {
    pub hits: Vec<crate::pages::Hit>,
    pub answer: Option<String>,
}

pub async fn fetch(call: &Call, endpoint: &Endpoint, urls: &[String]) -> Result<Vec<Page>> {
    match endpoint.api {
        Api::Exa => exa::contents(call, endpoint, urls).await,
        Api::Firecrawl => Ok(firecrawl::scrape_all(call, endpoint, urls).await),
        Api::Tavily => tavily::extract(call, endpoint, urls).await,
        Api::Brave => bail!("Brave Search has no page fetch API"),
        Api::TinyFish => tinyfish::fetch(call, endpoint, urls).await,
    }
}

pub async fn web_search(
    call: &Call,
    endpoint: &Endpoint,
    query: &str,
    urls: &[String],
) -> Result<StreamResult> {
    let label = endpoint.api.label();
    call.progress(&format!("Searching the web with {label}..."));
    let found = match endpoint.api {
        Api::Exa => exa::search(call, endpoint, query).await?,
        Api::Firecrawl => firecrawl::search(call, endpoint, query).await?,
        Api::Brave => brave::search(call, endpoint, query).await?,
        Api::Tavily => tavily::search(call, endpoint, query).await?,
        Api::TinyFish => tinyfish::search(call, endpoint, query).await?,
    };
    let mut result = search_result(
        query,
        label,
        endpoint.api.id(),
        &found.hits,
        found.answer.as_deref(),
    );
    if !urls.is_empty() && endpoint.api.fetches_urls() {
        call.progress(&format!("Fetching {} URL(s) with {label}...", urls.len()));
        add_pages(&mut result, &fetch(call, endpoint, urls).await?);
    } else if !urls.is_empty() {
        result.text.push_str(&format!(
            "\n\n{label} cannot fetch pages; these URLs were not read:\n{}",
            urls.join("\n")
        ));
    }
    Ok(result)
}

pub async fn url_context(
    call: &Call,
    endpoint: &Endpoint,
    query: &str,
    urls: &[String],
) -> Result<StreamResult> {
    let pages = fetch(call, endpoint, urls).await?;
    Ok(url_context_result(query, endpoint.api.id(), &pages))
}

/// Joins snippet lists into one line.
fn join_snippets(snippets: &[String]) -> Option<String> {
    let parts: Vec<&str> = snippets
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join(" ... "))
}

/// Replaces `.search.` with `.fetch.` in a TinyFish host URL for mock/custom bases.
fn sibling_url(base_url: &str, from: &str, to: &str) -> String {
    let needle = format!(".{from}.");
    if base_url.contains(&needle) {
        base_url.replacen(&needle, &format!(".{to}."), 1)
    } else {
        base_url.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::sibling_url;

    #[test]
    fn sibling_url_swaps_the_host_subdomain() {
        assert_eq!(
            sibling_url("https://api.search.tinyfish.ai", "search", "fetch"),
            "https://api.fetch.tinyfish.ai"
        );
    }

    #[test]
    fn sibling_url_is_a_no_op_without_the_subdomain() {
        assert_eq!(
            sibling_url("http://127.0.0.1:8080", "search", "fetch"),
            "http://127.0.0.1:8080"
        );
    }
}
