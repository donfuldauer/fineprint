/* This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
 * If a copy of the MPL was not distributed with this file, You can obtain one at
 * https://mozilla.org/MPL/2.0/. */

/* REQ-NFR-003: one fresh C engine per vector. Emit both results for check.py. */
#include "fineprint.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* Only inspect our own compact replay result. Copy the decimal session id
 * unchanged into the one-element JSON argument list. */
static int terminal(struct FpEngine *engine, const uint8_t *data, size_t size) {
    const char key[] = "\"session\":";
    const size_t len = sizeof key - 1;
    for (size_t i = 0; i + len < size; ++i) {
        if (memcmp(data + i, key, len)) continue;
        size_t start = i + len;
        size_t end = start;
        while (end < size && data[end] >= '0' && data[end] <= '9') ++end;
        if (end == start || end - start > 20) return 1;
        uint8_t args[22] = {'['};
        memcpy(args + 1, data + start, end - start);
        args[end - start + 1] = ']';
        FpResult r = fp_call(engine, FP_JSON, "getGameOver", args, end - start + 2);
        fwrite(r.data, 1, r.len, stdout);
        fputc('\n', stdout);
        fp_buffer_free(r.data, r.len);
        return r.code != FP_OK;
    }
    return 1;
}

static int run(struct FpEngine *engine, const char *path, int replay) {
    FILE *file = fopen(path, "rb");
    if (!file) return 1;
    if (fseek(file, 0, SEEK_END)) { fclose(file); return 1; }
    long length = ftell(file);
    rewind(file);
    if (length <= 0) { fclose(file); return 1; }
    size_t n = (size_t)length;
    uint8_t *bytes = malloc(n);
    if (!bytes || fread(bytes, 1, n, file) != n) {
        fclose(file);
        free(bytes);
        return 1;
    }
    fclose(file);
    FpResult r = replay ? fp_import(engine, FP_JSON, "loadReplayLog", bytes, n)
                        : fp_call(engine, FP_JSON, "registerCardDefinitions", bytes, n);
    free(bytes);
    FILE *out = r.code == FP_OK ? stdout : stderr;
    fwrite(r.data, 1, r.len, out);
    fputc('\n', out);
    int failed = r.code != FP_OK || (replay && terminal(engine, r.data, r.len));
    fp_buffer_free(r.data, r.len);
    return failed;
}

int main(int argc, char **argv) {
    if (argc != 3) return 1;
    struct FpEngine *engine = fp_engine_new();
    if (!engine) return 1;
    int failed = run(engine, argv[1], 0) || run(engine, argv[2], 1);
    fp_engine_free(engine);
    return failed;
}
