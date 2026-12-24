# Workflows

Two programs that run for longer than a process. `telos workflow` keeps each run in a folder and takes it up again with every
command ([how it works](../../docs/cli.md#workflows)). `--at` stands in for the clock here, so you don't have to wait a day.

## A trip that waits for an approval

[trip.telos](trip.telos) books a flight and a hotel, waits up to a day for a yes, then charges.

```sh
cd examples/workflow
D=$(mktemp -d)
telos workflow start --at 0 $D trip trip.telos '"JFK-LIS"' '"Lisbon"'
# ask trip/0/0 Flights.Book("JFK-LIS")
telos workflow answer --at 1 $D trip/0/0 'Ok("ticket-1")'
# ask trip/0/1 Hotels.Reserve("Lisbon")
telos workflow answer --at 2 $D trip/0/1 'Ok("room-1")'
# receive trip/0/2 "approval"
# sleep trip/0/3 until 86402
```

Nobody answers, so a day later the bookings are cancelled, last to first:

```sh
telos workflow tick --at 86402 $D
# ask trip/0/4 Hotels.Release("room-1")
telos workflow answer --at 86403 $D trip/0/4 '()'
# ask trip/0/5 Flights.Cancel("ticket-1")
telos workflow answer --at 86404 $D trip/0/5 '()'
# done trip Err(NotApproved)
```

With `telos workflow signal --at 3 $D trip approval yes` before that, it asks for `Payments.Charge(42000)` instead.

## A subscription that never ends

[subscription.telos](subscription.telos) charges every 30 days until a `cancel` message comes. After three charges it starts over
with an empty journal.

```sh
D=$(mktemp -d)
telos workflow start --at 0 $D sub subscription.telos '{ cents: 900, paid: 0 }'
# receive sub/0/0 "cancel"
# sleep sub/0/1 until 2592000
telos workflow tick --at 2592000 $D
# ask sub/0/2 Payments.Charge(900)
```
