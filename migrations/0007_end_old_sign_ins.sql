-- Once, everybody signs in again. Browsers kept the sign-in cookie of payments.teamofsilicons.com until 2026-12-29, and now
-- keep one of backend.payments.teamofsilicons.com: signing out there can't end a sign-in left under the old name.
-- A row doesn't say whether a browser or the command line made it, so those of the command line and of Silicons end too.
-- Nothing else is touched. Whoever comes with one gets session_expired, as after signing out.
UPDATE sessions SET revoked = true WHERE NOT revoked;
