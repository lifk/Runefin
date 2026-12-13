#ifndef _RUNEFIN_TIZEN_H_
#define _RUNEFIN_TIZEN_H_

#include <stdbool.h>
#include <tizen.h>

#ifdef __cplusplus
extern "C" {
#endif

EXPORT_API int runefin_tizen_surface(void *window, void **display, void **surface);

#ifdef __cplusplus
}
#endif
#endif
