/* This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
 * If a copy of the MPL was not distributed with this file, You can obtain one at
 * https://mozilla.org/MPL/2.0/. */

/* REQ-NFR-003: one fresh C engine per vector. Emit both results for check.py. */
#include "fineprint.h"
#include <stdio.h>
#include <stdlib.h>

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
    fp_buffer_free(r.data, r.len);
    return r.code != FP_OK;
}

int main(int argc, char **argv) {
    if (argc != 3) return 1;
    struct FpEngine *engine = fp_engine_new();
    if (!engine) return 1;
    int failed = run(engine, argv[1], 0) || run(engine, argv[2], 1);
    fp_engine_free(engine);
    return failed;
}
