-- Which Silicon Accounts signed a session in. Its tokens are only ever sent back there: after the server is pointed
-- at another Accounts, everyone signs in again. Every session until now came from Team of Silicons' own.
-- Safe to run twice, so an earlier release can be put back and this one installed again (deploy/README.md).
-- It only adds: saved photo links keep their old address and are turned into today's when read (endpoints::photos).
ALTER TABLE sessions ADD COLUMN IF NOT EXISTS accounts text NOT NULL DEFAULT 'https://backend.accounts.teamofsilicons.com';
