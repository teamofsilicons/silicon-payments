"""The checks of daily-check.sh. Two copies and the stand-in for Razorpay go through two weeks, with their clocks moved together.
A day is over at midnight UTC, 05:30 in India: 06:30 here is noon there, and 12:30 is 18:00."""
import datetime
import threading
import time
import uuid

from pods import Server, StandIn, at_once, check, check_logs, finish, rows, sql

DAY = 86_400
standin, one, two = StandIn(), Server("copy-1"), Server("copy-2")
assert standin.ready(path="/control/counts") and one.ready() and two.ready()
admin, rita = one.sign_in("admin"), one.sign_in("rita")
START = (int(time.time()) // DAY + 1) * DAY


def name(day):
    return datetime.datetime.fromtimestamp(START + day * DAY, datetime.timezone.utc).strftime("%Y-%m-%d")


def at(day, clock):
    """Moves every clock to this moment. It never goes back, not even for an instant."""
    hours, minutes, seconds = (int(part) for part in (clock + ":00")[:8].split(":"))
    wanted = START + day * DAY + hours * 3600 + minutes * 60 + seconds
    standin.set(clock=wanted - time.time())
    for copy in (one, two):
        ahead = wanted - copy.post("/v1/dev/clock").body["now"]
        copy.post("/v1/dev/clock", {"advance_days": (ahead + 0.5) / DAY})


def timed_work(*copies):
    answers = at_once(*[lambda c=c: c.post("/v1/dev/tick", timeout=60) for c in copies or (one, two)])
    assert all(a.status == 200 for a in answers), answers
    return sum(a.body.get("reconciled", 0) for a in answers)


def check_now(copy=one, day=None):
    answer = copy.post("/v1/admin/reconcile", {"day": day} if day else {}, token=admin.token, timeout=60)
    assert answer.status == 200, answer
    return answer.body["report"]


def checks(day):
    return rows(f"SELECT ok,report,created_at FROM reconciliations WHERE day='{name(day)}' ORDER BY id")


def whole(day):
    return [c for c in checks(day) if c["report"].get("whole_day")]


def named(report):
    return [p.get("payment_id") for p in report["problems"]]


def unknown_payment(status="captured"):
    """Razorpay takes money for something we know nothing about. Only the check can find it."""
    order = standin.post("/rzp/orders", {"amount": 9000, "currency": "INR", "receipt": uuid.uuid4().hex}).body
    return standin.pay(order["id"], status)["id"]


def paid_but_nobody_told_us(cents, status="captured"):
    started = one.post("/v1/topups", {"cents": cents, "country": "IN"}, token=rita.token)
    assert started.status == 200, started
    return standin.pay(started.body["razorpay"]["order_id"], status)["id"]


def captured(*payments):
    for payment in payments:
        standin.post("/control/payment", {"id": payment, "status": "captured"})


def balance():
    return int(sql(f"SELECT COALESCE(sum(cents),0) FROM balances WHERE owner_id='{rita.uuid}' AND mode='live'"))


def overview():
    return one.get("/v1/admin/overview", token=admin.token).body


class Slow:
    """Razorpay answers a check so slowly that something else happens meanwhile. What it answers is from before the wait."""

    def __init__(self, seconds, call):
        standin.reset()
        standin.set(check_wait=seconds)
        self.answer = []
        self.thread = threading.Thread(target=lambda: self.answer.append(call()), daemon=True)
        self.thread.start()
        until = time.monotonic() + 20
        while not standin.log("reconcile"):
            assert time.monotonic() < until, "Razorpay was never asked"
            time.sleep(0.03)
        standin.set(check_wait=0)

    def running(self):
        return self.thread.is_alive()

    def end(self):
        self.thread.join(30)
        return self.answer[0]


print("\n--- Pressed at noon, a payment at 18:00")
at(0, "06:30")
timed_work()
noon = check_now()
seen = overview()
check("The button says itself that it saw only a part of the day", noon["whole_day"] is False and noon["problems"] == [] and noon["day"] == name(0), f"{noon['day']}, {noon['razorpay_captured']} payments")
check("The admin pages get both: the last whole day, and today as a part", seen["last_whole_day"]["day"] == name(-1) and seen["last_whole_day"]["whole_day"] is True
      and seen["last_reconciliation"]["day"] == name(0) and seen["last_reconciliation"]["whole_day"] is False, f"{seen['last_whole_day']['day']}, {seen['last_reconciliation']['day']}")
at(0, "12:30")
lost, _ = unknown_payment(), paid_but_nobody_told_us(1500)
early = timed_work()
at(0, "23:59:50")
early += timed_work()
check("Before the day is over nothing checks it by itself", early == 0 and len(checks(0)) == 1, f"{early}, {len(checks(0))} rows")
at(1, "00:00:05")
standin.reset()
done, night = timed_work(), whole(0)
check("At 05:30 the nightly check finds the payment that nobody knows, and adds the one nobody told us about",
      done == 1 and len(night) == 1 and named(night[0]["report"]) == [lost] and night[0]["report"]["razorpay_captured"] == 2 and night[0]["report"]["fixed"] == 1 and balance() == 1500,
      f"{[c['report']['razorpay_captured'] for c in night]} payments, balance {balance()}")
done = timed_work() + timed_work()
check("Two copies, three passes: the day is checked once", done == 0 and len(whole(0)) == 1 and len([e for e in standin.log("reconcile") if e["since"] == START]) == 1, f"{len(whole(0))} result")

print("\n--- Pressed twice")
at(1, "06:30")
paid_but_nobody_told_us(700)
twice = at_once(check_now, lambda: check_now(two))
third = check_now()
check("Two people at the same moment, and once more: each says it is a part, and the money is added once", all(r["whole_day"] is False and r["problems"] == [] for r in (*twice, third)) and balance() == 2200, f"balance {balance()}")
seen = overview()
check("Three times nothing wrong today does not hide what the night found", seen["last_whole_day"]["day"] == name(0) and seen["last_whole_day"]["ok"] is False and seen["last_reconciliation"]["ok"] is True, seen["last_whole_day"]["day"])
at(1, "12:30")
lost = unknown_payment()
at(2, "00:00:05")
done, night = timed_work(), whole(1)
check("The nightly check still finds the payment from 18:00", done == 1 and len(night) == 1 and named(night[0]["report"]) == [lost], f"{len(checks(1))} rows, {len(night)} of the whole day")

print("\n--- Pressed just before 05:30, and at 05:30 it still runs")
at(2, "23:59:50")
press = Slow(5, check_now)
lost = unknown_payment()
at(3, "00:00:02")
done, night, still = timed_work(two), whole(2), press.running()
check("The nightly check does not wait for it, and finds the payment from the last seconds", still and done == 1 and len(night) == 1 and named(night[0]["report"]) == [lost], f"button still runs: {still}")
part = press.end()
last, seen = checks(2)[-1], overview()
check("The button ends after midnight, and is still only a part", part["whole_day"] is False and named(part) == [] and last["report"]["whole_day"] is False and last["created_at"] >= START + 3 * DAY, f"{last['created_at'] - START - 3 * DAY} s after midnight")
check("What the night found is still what the admin pages show for the day", seen["last_whole_day"]["day"] == name(2) and named(seen["last_whole_day"]["report"]) == [lost])

print("\n--- Pressed just before 05:30, and it ends before the nightly check begins")
at(3, "23:59:50")
press = Slow(3, check_now)
lost = unknown_payment()
at(4, "00:00:02")
part, late = press.end(), checks(3)[-1]["created_at"] >= START + 4 * DAY
done, night = timed_work(), whole(3)
check("It was saved after midnight, and the nightly check looks at the whole day all the same", late and part["whole_day"] is False and named(part) == [] and done == 1 and len(night) == 1 and named(night[0]["report"]) == [lost], f"{len(checks(3))} rows")

print("\n--- Pressed exactly while the nightly check runs")
at(4, "12:30")
lost = unknown_payment()
at(5, "00:00:05")
nightly = Slow(4, lambda: timed_work(one))
today, before = at_once(lambda: check_now(two), lambda: check_now(two, name(4)))
other, still = timed_work(two), nightly.running()
done = nightly.end()
check("Neither stops the other, and the second copy leaves the night to the first", still and done == 1 and other == 0 and today["whole_day"] is False and today["day"] == name(5), f"nightly still ran: {still}")
check("Whoever checks a day that is over sees all of it, the button too", before["whole_day"] is True and [named(c["report"]) for c in checks(4)] == [[lost], [lost]] and len(whole(4)) == 2)
check("After that the day is not checked again", timed_work() == 0 and len(checks(4)) == 2)

print("\n--- Results from the version before, which don't say whether they saw the whole day")
at(5, "12:30")
old = lambda day, made: sql(f"INSERT INTO reconciliations(day,ok,report,created_at) VALUES('{name(day)}',true,'{{\"razorpay_captured\":0,\"matched\":0,\"fixed\":0,\"books\":{{}},\"problems\":[]}}',{made})")
old(5, START + 5 * DAY + 45_000)
lost = unknown_payment()
at(6, "00:00:05")
done, night = timed_work(), whole(5)
check("One made during the day does not count: the nightly check runs, and finds the payment", done == 1 and len(night) == 1 and named(night[0]["report"]) == [lost])
at(6, "12:30")
old(6, START + 7 * DAY + 12)
at(7, "00:00:20")
listed = {(i["day"], i["created_at"]): i["whole_day"] for i in one.get("/v1/admin/list/reconciliations", token=admin.token).body["items"]}
check("One made in the night counts: the day is not checked again", timed_work() == 0 and len(checks(6)) == 1)
check("The list says for each whether it saw the whole day", listed[name(5), START + 5 * DAY + 45_000] is False and listed[name(6), START + 7 * DAY + 12] is True and set(map(type, listed.values())) == {bool}, f"{len(listed)} rows")

print("\n--- Begun just before 05:30, and captured after the nightly check")


def night_of(day):
    """The check at 05:30 that is about this day: (new payments, those from the days before, what it named)."""
    at(day + 1, "00:00:05")
    assert timed_work() == 1, day
    report = whole(day)[-1]["report"]
    return report["razorpay_captured"], report["late"], named(report)


night_of(7)
at(8, "23:59:50")
hour = unknown_payment("created"), paid_but_nobody_told_us(900, "created")
day = unknown_payment("created"), paid_but_nobody_told_us(300, "failed")
days = unknown_payment("created")
first, before = night_of(8), balance()
check("The night sees nothing yet: Razorpay has captured none of them", first == (0, 0, []) and before == 2200, first)
at(9, "01:00:05")
captured(*hour)
at(9, "06:30")
noon = check_now()
second = night_of(9)
check("Captured one hour after the check: the next night finds the payment nobody knows, and adds the money of the other", second == (2, 2, [hour[0]]) and balance() == 3100, f"{second}, balance {balance()}")
check("Check Now had already shown them, as a part of the day, and that didn't use them up", noon["whole_day"] is False and noon["late"] == 2 and named(noon) == [hour[0]] and noon["fixed"] == 1)
at(10, "00:00:30")
captured(*day)
third = night_of(10)
check("Captured a day after the check: found by the night after that, and the ones from before are not counted again", third == (2, 2, [day[0]]) and balance() == 3400, f"{third}, balance {balance()}")
fourth = night_of(11)
check("No night counts any of them a second time", fourth == (0, 0, []) and balance() == 3400, fourth)
again = check_now(day=name(10)), check_now(day=name(8))
check("Asked again for a day, it says the same as before; the day on which they began doesn't count them too", [(r["razorpay_captured"], named(r)) for r in again] == [(2, [day[0]]), (0, [])])
night_of(12)
at(13, "23:00")
captured(days)
last = night_of(13)
check("Captured almost five days after the check: still found, once", last == (1, 1, [days]) and night_of(14) == (0, 0, []), last)
shown = [seen for seen in (overview()["last_whole_day"], overview()["last_reconciliation"], *one.get("/v1/admin/list/reconciliations", token=admin.token).body["items"], {"report": noon})]
check("The list of counted payments stays in the database", not [s for s in shown if "counted" in s["report"]] and any(c["report"].get("counted") for c in checks(9)), f"{len(shown)} results")

print("\n--- A day long ago")
report, seen = check_now(day="2026-1-5"), overview()
check("Asked for as 2026-1-5 it is saved as 2026-01-05, and the newest day stays the one that is shown", report["day"] == "2026-01-05" and report["whole_day"] is True and seen["last_whole_day"]["day"] == name(14), seen["last_whole_day"]["day"])

check_logs([one.name, two.name], allowed=("Our records do not match Razorpay's",))
finish()
