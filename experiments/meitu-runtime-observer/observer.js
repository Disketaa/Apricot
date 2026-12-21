'use strict';
(() => {
  const target = 'com.mt.mtxx.mtxx';
  const emit = (event, fields = {}) => console.log(JSON.stringify({
    source: 'meitu.activity', event, pid: Process.id, epochMs: Date.now(), ...fields,
  }));
  if (typeof Java === 'undefined' || !Java.available) return emit('java_unavailable');

  const hooks = [];
  let timer;
  function stop(reason) {
    if (!hooks.length) return;
    try {
      Java.performNow(() => {
        while (hooks.length) {
          hooks[hooks.length - 1].implementation = null;
          hooks.pop();
        }
      });
      clearTimeout(timer);
      emit('unhooked', { reason });
    } catch { emit('unhook_failed', { reason }); }
  }
  globalThis.stopMeituObserver = () => stop('operator');
  Script.bindWeak(globalThis, () => stop('unload'));
  try {
    Java.performNow(() => {
      const App = Java.use('android.app.Application');
      const uid = Java.use('android.os.Process').myUid();
      if (uid < 10000 || uid >= 20000 || String(App.getProcessName()) !== target) {
        return emit('wrong_process_or_profile', { uid });
      }
      const Activity = Java.use('android.app.Activity');
      const clock = Java.use('android.os.SystemClock');
      let remaining = 40;
      for (const phase of ['onResume', 'onPause']) {
        const original = Activity[phase].overload();
        original.implementation = function () {
          const result = original.call(this);
          try {
            if (remaining > 0) {
              const display = this.getDisplay();
              remaining--;
              emit('activity_callback', { phase, uid, activity: String(this.getClass().getName()),
                displayId: display ? display.getDisplayId() : null, elapsedMs: Number(clock.elapsedRealtime()) });
            }
          } catch { /* Never change the original callback's outcome. */ }
          return result;
        };
        hooks.push(original);
      }
      timer = setTimeout(() => stop('time_limit'), 120000);
      emit('hooked', { uid });
    });
  } catch {
    stop('setup_failed');
    emit('setup_failed');
  }
})();
