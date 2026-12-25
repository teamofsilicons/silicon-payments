-- Approvals (Razorpay tokens) that were ended here and still have to be ended at Razorpay, so at the bank.
CREATE TABLE rzp_revocations (
  token_id text PRIMARY KEY, customer_id text NOT NULL,
  created_at bigint NOT NULL, next_at bigint NOT NULL DEFAULT 0
);
