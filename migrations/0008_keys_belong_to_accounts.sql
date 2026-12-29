-- An Idempotency-Key now belongs to the account that sent it, not to one sign-in. A browser's saved answers were kept under
-- its sign-in, whose row names the account, so they are copied to the account: a retry after signing in again finds them.
-- The command line's and a Silicon's own were kept under a checksum that no row leads back from, so those stay behind.
-- Nothing is changed or removed. If two sign-ins of one account used the same key, the first use counts.
INSERT INTO operations(scope,key,request,status,response,created_at)
SELECT 'account:' || s.owner, o.key, o.request, o.status, o.response, o.created_at
FROM operations o JOIN sessions s ON s.hash = o.scope ORDER BY o.created_at
ON CONFLICT DO NOTHING;
