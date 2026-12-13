#include "runefin_tizen.h"

#include <Elementary.h>
#include <Ecore_Evas.h>
#include <dlfcn.h>

#ifndef RTLD_DEFAULT
#define RTLD_DEFAULT ((void *)0)
#endif

/* The Tizen 6.0 iot-headed rootstrap has the Ecore_Wl2 headers but not the library; the
   TV's Tizen 9 stack owns it. Resolve the Wayland accessors at run time so the probe can
   report which ABI the device has. */
typedef void *(*window_get_fn)(const void *ee);
typedef void *(*display_of_fn)(const void *window);
typedef void *(*display_fn)(void *display);
typedef void *(*display_noarg_fn)(void);
typedef void *(*surface_fn)(void *window);

EXPORT_API int
runefin_tizen_surface(void *window, void **display, void **surface)
{
    Evas_Object *win = window;
    Ecore_Evas *ee = ecore_evas_object_ecore_evas_get(win);
    if (!ee) return -1;

    void *wl2 = dlopen("libecore_wl2.so.1", RTLD_LAZY | RTLD_GLOBAL);
    if (!wl2) wl2 = dlopen("libecore_wl2.so", RTLD_LAZY | RTLD_GLOBAL);
    if (wl2) {
        window_get_fn window_get = (window_get_fn)dlsym(RTLD_DEFAULT, "ecore_evas_wayland2_window_get");
        display_of_fn display_of = (display_of_fn)dlsym(wl2, "ecore_wl2_window_display_get");
        display_fn display_get = (display_fn)dlsym(wl2, "ecore_wl2_display_get");
        surface_fn surface_get = (surface_fn)dlsym(wl2, "ecore_wl2_window_surface_get");
        if (window_get && display_of && display_get && surface_get) {
            void *wl = window_get(ee);
            if (!wl) return -2;
            void *d = display_of(wl);
            void *s = surface_get(wl);
            *display = d ? display_get(d) : NULL;
            *surface = s;
            return (d && s) ? 0 : -3;
        }
        return -4;
    }

    void *wl1 = dlopen("libecore_wl.so.1", RTLD_LAZY | RTLD_GLOBAL);
    if (wl1) {
        window_get_fn window_get = (window_get_fn)dlsym(RTLD_DEFAULT, "ecore_evas_wayland_window_get");
        surface_fn surface_get = (surface_fn)dlsym(wl1, "ecore_wl_window_surface_get");
        display_noarg_fn display_get = (display_noarg_fn)dlsym(wl1, "ecore_wl_display_get");
        if (window_get && surface_get && display_get) {
            void *wl = window_get(ee);
            if (!wl) return -5;
            *surface = surface_get(wl);
            *display = display_get();
            return (*surface && *display) ? 0 : -6;
        }
    }
    return -7;
}
