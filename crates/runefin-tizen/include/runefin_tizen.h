#ifndef RUNEFIN_TIZEN_APP_H
#define RUNEFIN_TIZEN_APP_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Key codes accepted by runefin_tizen_key(). The .NET shell maps ElmSharp KeyNames to these
   stable values instead of leaking TV firmware key codes into the library. */
enum {
    RUNEFIN_TIZEN_KEY_UP = 1,
    RUNEFIN_TIZEN_KEY_DOWN = 2,
    RUNEFIN_TIZEN_KEY_LEFT = 3,
    RUNEFIN_TIZEN_KEY_RIGHT = 4,
    RUNEFIN_TIZEN_KEY_OK = 5,
    RUNEFIN_TIZEN_KEY_BACK = 6,
    RUNEFIN_TIZEN_KEY_PLAY_PAUSE = 7,
    RUNEFIN_TIZEN_KEY_REWIND = 8,
    RUNEFIN_TIZEN_KEY_FAST_FORWARD = 9,
    RUNEFIN_TIZEN_KEY_MENU = 10,
    RUNEFIN_TIZEN_KEY_INFO = 11,
    RUNEFIN_TIZEN_KEY_EXIT = 12,
    RUNEFIN_TIZEN_KEY_CHANNEL_UP = 13,
    RUNEFIN_TIZEN_KEY_CHANNEL_DOWN = 14
};

enum {
    RUNEFIN_TIZEN_POINTER_MOVE = 0,
    RUNEFIN_TIZEN_POINTER_DOWN = 1,
    RUNEFIN_TIZEN_POINTER_UP = 2
};

/* width/height are physical pixels; logical viewport = width/scale by height/scale.
   big_screen != 0 selects the 10-foot layout (design height 720). */
typedef struct {
    uint32_t width;
    uint32_t height;
    float scale;
    int32_t big_screen;
} RunefinTizenConfig;

/* display is the Evas window's wl_display, window its wl_surface (both from the C surface
   probe). Returns 0 when the GPU and surface are ready; non-zero names the failure through
   runefin_tizen_last_error(). All functions are main-thread only. */
int runefin_tizen_start(void *display, void *window, const RunefinTizenConfig *config);
/* Advances and presents only when needed; returns milliseconds until the next call. */
int runefin_tizen_frame(void);
void runefin_tizen_resize(int width, int height, float scale);
void runefin_tizen_key(int code, int pressed, int repeat);
void runefin_tizen_pointer(int x, int y, int action);
/* ElmSharp window handle whose Evas display AVPlay renders over. */
void runefin_tizen_set_player_window(void *window);
void runefin_tizen_video_rect(int x, int y, int width, int height, int visible);
void runefin_tizen_pause(void);
void runefin_tizen_resume(void);
void runefin_tizen_stop(void);
const char *runefin_tizen_last_error(void);

#ifdef __cplusplus
}
#endif

#endif
