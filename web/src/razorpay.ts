// Razorpay's checkout: the only way money comes in. Nothing here is believed until the server has confirmed it.
import { api } from "./api";

export type Started = {
  topup: { id: string; cents: number; status: string };
  paid: boolean;
  /** A payment was started and may still go through. */
  pending?: boolean;
  failure?: string;
  razorpay?: { key: string; order_id: string; amount: number; currency: string; name: string; description: string; customer_id?: string | null; recurring?: boolean; prefill?: { name?: string; email?: string } } | null;
  you_pay?: string;
  tax?: string;
  checkout?: any;
  newly_added?: boolean;
};

declare global {
  interface Window {
    Razorpay?: any;
  }
}

/** public/logo.svg, sent along because Razorpay's window can't read this site. */
const LOGO = `data:image/svg+xml;base64,${btoa('<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><rect width="200" height="200" fill="#181818"/><rect x="29" y="67" width="142" height="67" fill="#EDE8E0"/></svg>')}`;

let loading: Promise<void> | null = null;
function script() {
  loading ??= new Promise<void>((resolve, reject) => {
    const tag = document.createElement("script");
    tag.src = "https://checkout.razorpay.com/v1/checkout.js";
    tag.onload = () => resolve();
    tag.onerror = () => {
      loading = null;
      reject(new Error("Razorpay's checkout could not be loaded. Check your connection and try again."));
    };
    document.head.append(tag);
  });
  return loading;
}

const UNSURE = "Razorpay has not confirmed this payment yet. If money left your account, don’t pay again: it is added to your balance by itself, usually within minutes.";

/**
 * Opens Razorpay for a started top-up and answers with the server's confirmation. If the window is closed or the
 * confirmation fails, the server is asked once whether the payment went through anyway. It is only called unpaid when
 * that is certain: being told to try again while a payment is on its way would charge the buyer twice.
 */
export async function finish(started: Started, contact?: string): Promise<Started> {
  if (started.paid || !started.razorpay) return started;
  await script();
  const r = started.razorpay;
  const id = started.topup.id;
  return new Promise<Started>((resolve, reject) => {
    const unsure = () => reject(new Error(UNSURE));
    const check = () => api<Started>(`/v1/topups/${id}/check`, "POST");
    const checkout = new window.Razorpay({
      key: r.key,
      order_id: r.order_id,
      amount: r.amount,
      currency: r.currency,
      name: r.name,
      description: r.description,
      prefill: { ...r.prefill, contact },
      image: LOGO,
      // Our ink, and none of the seasonal drawings Razorpay puts beside the card form.
      // shortcut: the last two are in checkout.js but not in Razorpay's docs; if a drawing is back, look for their new names.
      theme: { color: "#181818", festivities: { enabled: false }, sidebar_graphic: { enabled: false } },
      ...(r.customer_id ? { customer_id: r.customer_id } : {}),
      ...(r.recurring ? { recurring: "1" } : {}),
      handler: (paid: { razorpay_payment_id: string; razorpay_signature: string }) =>
        api<Started>(`/v1/topups/${id}/confirm`, "POST", { razorpay_payment_id: paid.razorpay_payment_id, razorpay_signature: paid.razorpay_signature }).catch(check).then(done => (done.paid || done.failure ? resolve(done) : unsure()), unsure),
      modal: { ondismiss: () => check().then(done => (done.pending ? unsure() : resolve(done)), unsure), confirm_close: true },
    });
    checkout.open();
  });
}
