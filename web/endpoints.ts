// Every teamofsilicons.com address the site knows. Nothing else spells one out.

/** What pages call, unless SILICON_PAYMENTS_BACKEND_URL names another one (vite.config.ts). vercel.json sends sign-ins there too. */
export const PAYMENTS_BACKEND_URL = "https://backend.payments.teamofsilicons.com";
/** Sites a person can open. The server names its own in /v1/meta; these stand in until it has answered. */
export const ACCOUNTS_URL = "https://accounts.teamofsilicons.com";
export const DEVELOPERS_URL = "https://developers.teamofsilicons.com";
