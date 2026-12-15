#include "runefin_tizen.h"

#include <Elementary.h>
#include <Ecore_Evas.h>
#include <dlfcn.h>

/* The Tizen 6.0 iot-headed rootstrap has the Ecore_Wl2 headers but not the library; the
   TV's Tizen 9 stack owns it. The window is an Elm Sharp Elm_Window whose Evas canvas
   owns the Ecore_Evas; ask Ecore for the Wayland window directly (Ecore_Evas exports
   both the v2 and v1 getters), then resolve the Ecore_Wl2 accessors at run time so the
   probe can report which ABI the device has. */
typedef void *(*display_of_fn)(const void *window);
typedef void *(*display_fn)(void *display);
typedef void *(*display_noarg_fn)(void);
typedef void *(*surface_fn)(void *window);

EXPORT_API int
runefin_tizen_surface(void *window, void **display, void **surface)
{
    Evas_Object *win = window;
    if (!win) return -1;
    Evas *evas = evas_object_evas_get(win);
    if (!evas) return -2;
    Ecore_Evas *ee = ecore_evas_ecore_evas_get(evas);
    if (!ee) return -3;

    void *wl = ecore_evas_wayland2_window_get(ee);
    if (wl) {
        void *wl2 = dlopen("libecore_wl2.so.1", RTLD_LAZY | RTLD_GLOBAL);
        if (!wl2) wl2 = dlopen("libecore_wl2.so", RTLD_LAZY | RTLD_GLOBAL);
        if (!wl2) return -4;
        display_of_fn display_of = (display_of_fn)dlsym(wl2, "ecore_wl2_window_display_get");
        display_fn display_get = (display_fn)dlsym(wl2, "ecore_wl2_display_get");
        surface_fn surface_get = (surface_fn)dlsym(wl2, "ecore_wl2_window_surface_get");
        if (!display_of || !display_get || !surface_get) return -5;
        void *d = display_of(wl);
        void *s = surface_get(wl);
        *display = d ? display_get(d) : NULL;
        *surface = s;
        return (d && s) ? 0 : -6;
    }

    void *wl1 = ecore_evas_wayland_window_get(ee);
    if (wl1) {
        void *wl1lib = dlopen("libecore_wl.so.1", RTLD_LAZY | RTLD_GLOBAL);
        if (!wl1lib) return -7;
        display_noarg_fn display_get = (display_noarg_fn)dlsym(wl1lib, "ecore_wl_display_get");
        surface_fn surface_get = (surface_fn)dlsym(wl1lib, "ecore_wl_window_surface_get");
        if (!display_get || !surface_get) return -8;
        *surface = surface_get(wl1);
        *display = display_get();
        return (*surface && *display) ? 0 : -9;
    }
    return -10;
}
