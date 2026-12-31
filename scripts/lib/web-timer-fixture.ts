import { readFile } from 'node:fs/promises'
import vm from 'node:vm'

// Web tests exercise the shared timer implementation, not a native engine.
// Exercise the packed guest as well as its authoring source. Native frame
// delivery, ownership and checkpoints are covered in canvas_owned_page.
export async function webTimers(clock: { now: number }, variant = 'source', root = new URL('../../', import.meta.url)) {
  const path = variant === 'source' ? 'src/timer-tasks.ts' : 'generated/guest/src/timer-tasks.js'
  const text = await readFile(new URL(`crates/container-core/${path}`, root), 'utf8')
  const DateClock = class extends Date { static now() { return clock.now } }
  const context = vm.createContext({ Date: DateClock })
  return vm.runInContext(`
    const __container_events = [];
    function __container_report_error(error) { throw error; }
    ${text}
    // This synchronous stand-in verifies only the Web clock/wrapper. Native
    // engine tests separately prove checkpoints between callback tasks.
    ({ schedule: __container_schedule, cancel: __container_cancel_timer, drain(now) {
      __container_timer_begin(now);
      while (__container_timer_task()) {}
      return __container_timer_end();
    } })
  `, context)
}
