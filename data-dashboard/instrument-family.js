"use strict";

// Shared by the availability page, the coverage API and the stats picker.
function instrumentFamily(rawId, exchange) {
  // A Hyperliquid builder-dex symbol includes a namespace (XYZ.GOLDUSDCP).
  const market = String(rawId).toUpperCase().split(".").pop();
  let base;
  if (["UNIV3", "UNIV4", "SLIPSTREAM"].includes(exchange)) {
    // Only CLMM symbols end in a fee or tick spacing. Pendle address
    // prefixes can also be entirely numeric. See venues/src/clmm for quotes.
    const pair = market.replace(/_\d+$/, "");
    base = pair.replace(/(?:USDT0|USDT|USDC|USDE|USDH|AUSD|USD|WETH|ETH|MON|HYPE)$/, "");
  } else {
    base = market.replace(/(?:AUSD|USDT|USDC|USD)P?$/, "").replace(/[-/]$/, "");
  }
  return ({ WETH: "ETH", CBBTC: "BTC", WBTC: "BTC", XAUT0: "XAUT" })[base] || base;
}

if (typeof module !== "undefined") module.exports = { instrumentFamily };
