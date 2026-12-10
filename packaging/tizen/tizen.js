// Tizen TV bootstrap, loaded before the app module. It gives the remote the keys the app already
// understands and starts a first install in the TV layout.
//
// Tizen sends Back as keyCode 10009, which has no standard KeyboardEvent.key; Rune's input ignores
// it. The same is true of the media keys (play/pause, rewind, fast-forward). So this translates
// those key codes into Escape, Space and left/right on the canvas. Arrow/Enter/Back are delivered
// without registration; the media keys are registered with Tizen's TVInputDevice API.
(() => {
    const CONFIG = "runefin.config";
    try {
        // The desktop defaults to the desk UI when no mode is saved. A TV app has a remote and no
        // pointer, so a fresh install starts in the big-screen layout. An existing config (an
        // update) is left exactly as the reader left it.
        if (!localStorage.getItem(CONFIG)) {
            localStorage.setItem(CONFIG, 'ui_mode = "big-screen"\n');
        }
    } catch (_) {
        // Storage can be unavailable on a locked-down device; the app still runs.
    }

    const send = (key, code, keyCode, target) => {
        const where = target || document.querySelector("canvas") || document.body;
        if (!where) return;
        for (const type of ["keydown", "keyup"]) {
            const event = new KeyboardEvent(type, {
                key, code, bubbles: true, cancelable: true, composed: true,
            });
            // The legacy keyCode/which fields are not part of KeyboardEventInit in every engine;
            // define them so a handler that still reads them sees the real remote code.
            try {
                Object.defineProperty(event, "keyCode", { get: () => keyCode });
                Object.defineProperty(event, "which", { get: () => keyCode });
            } catch (_) {}
            where.dispatchEvent(event);
        }
    };

    const BACK = 10009;
    const EXIT = 10182;
    const MEDIA = {
        10252: [" ", "Space", 32], // MediaPlayPause
        19: [" ", "Space", 32], // MediaPause
        415: [" ", "Space", 32], // MediaPlay
        412: ["ArrowLeft", "ArrowLeft", 37], // MediaRewind
        417: ["ArrowRight", "ArrowRight", 39], // MediaFastForward
    };

    window.addEventListener("keydown", (event) => {
        const code = event.keyCode;
        if (code === EXIT) {
            // Back is the app's own Back on every screen; Exit is how a TV reader leaves.
            event.preventDefault();
            event.stopImmediatePropagation();
            try {
                window.tizen.application.getCurrentApplication().exit();
            } catch (_) {}
            return;
        }
        const mapped = code === BACK ? ["Escape", "Escape", 27] : MEDIA[code];
        if (!mapped) return;
        // Keep the TV from acting on the key itself: the app decides what Back closes.
        event.preventDefault();
        event.stopImmediatePropagation();
        send(...mapped);
    }, true);

    const register = () => {
        try {
            const device = window.tizen && window.tizen.tvinputdevice;
            if (device && device.registerKeyBatch) {
                device.registerKeyBatch(["MediaPlayPause", "MediaRewind", "MediaFastForward"]);
            } else if (device && device.registerKey) {
                for (const key of ["MediaPlayPause", "MediaRewind", "MediaFastForward"]) {
                    device.registerKey(key);
                }
            }
        } catch (_) {
            // An older firmware simply keeps the unregistered keys; arrows/Enter/Back still work.
        }
    };
    if (document.readyState === "complete") register();
    else window.addEventListener("load", register, { once: true });
})();
