// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.


#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include "fineprint.h"

typedef FpResult (*Entry)(FpEngine *, uint32_t, const uint8_t *, size_t);
static const struct { const char *name; Entry invoke; } methods[] = {
    {"getEngineInfo", fp_get_engine_info},
    {"registerCardDatabase", fp_register_card_database},
    {"registerCardOverrides", fp_register_card_overrides},
    {"getCardSupportReport", fp_get_card_support_report},
    {"validateDeck", fp_validate_deck},
    {"createMatch", fp_create_match},
    {"forkMatch", fp_fork_match},
    {"serializeState", fp_serialize_state},
    {"deserializeState", fp_deserialize_state},
    {"exportReplayLog", fp_export_replay_log},
    {"loadReplayLog", fp_load_replay_log},
    {"getOmniscientState", fp_get_omniscient_state},
    {"getPlayerView", fp_get_player_view},
    {"getDomainEvents", fp_get_domain_events},
    {"getPendingChoice", fp_get_pending_choice},
    {"inspectObject", fp_inspect_object},
    {"explainLegality", fp_explain_legality},
    {"previewAutoTap", fp_preview_auto_tap},
    {"submitAction", fp_submit_action},
    {"concede", fp_concede},
    {"submitTimeout", fp_submit_timeout},
    {"setPlayerYields", fp_set_player_yields},
    {"proposeShortcut", fp_propose_shortcut},
    {"executeSandboxCommand", fp_execute_sandbox_command},
};

static void release(FpResult result) {
    assert(result.data && result.len > 0);
    fp_buffer_free(result.data, result.len);
}

static void ok(FpResult result) {
    if (result.code != FP_OK) {
        fwrite(result.data, 1, result.len, stderr);
        fputc('\n', stderr);
        abort();
    }
    release(result);
}

/* REQ-NFR-002 and REQ-API-001. Every named wrapper is called, plus the
   generic dispatcher for auxiliary methods. Compare the entire response,
   including every state hash, to a separately generated Rust transcript. */
static uint64_t replay(FpEngine *engine, FILE *file) {
    enum { MAX_LINE = 8 * 1024 * 1024 };
    char *line = malloc(MAX_LINE);
    unsigned seen[sizeof(methods) / sizeof(methods[0])] = { 0 };
    uint64_t session = 0;
    assert(line);
    while (fgets(line, MAX_LINE, file)) {
        char *name = line;
        char *args = strchr(name, '\t');
        assert(args);
        *args++ = '\0';
        char *expected = strchr(args, '\t');
        assert(expected);
        *expected++ = '\0';
        assert(strchr(expected, '\n'));
        expected[strcspn(expected, "\r\n")] = '\0';
        Entry method = NULL;
        for (size_t i = 0; i < sizeof(methods) / sizeof(methods[0]); ++i) {
            if (strcmp(name, methods[i].name) == 0) {
                method = methods[i].invoke;
                seen[i]++;
                break;
            }
        }
        const uint8_t *data = (const uint8_t *)args;
        const size_t len = strlen(args);
        FpResult result = method ? method(engine, FP_JSON, data, len)
                                 : fp_call(engine, FP_JSON, name, data, len);
        if (strcmp(expected, "!") == 0) {
            assert(result.code == FP_ENGINE_ERROR);
        } else if (result.code != FP_OK || result.len != strlen(expected)
                   || memcmp(result.data, expected, result.len) != 0) {
            fprintf(stderr, "C ABI mismatch on %s (error %d)\n", name, (int)result.code);
            abort();
        }
        if (strcmp(name, "createMatch") == 0) {
            session = strtoull(expected, NULL, 10);
        }
        release(result);
    }
    assert(!ferror(file) && session);
    for (size_t i = 0; i < sizeof(methods) / sizeof(methods[0]); ++i) {
        assert(seen[i]);
    }
    free(line);
    return session;
}

int main(int argc, char **argv) {
    assert(argc == 2);
    FILE *file = fopen(argv[1], "r");
    assert(file);
    FpEngine *engine = fp_engine_new();
    assert(engine);
    const uint64_t id = replay(engine, file);
    fclose(file);
    FpResult state = fp_export(engine, "serializeState", id);
    assert(state.code == FP_OK);
    ok(fp_import(engine, FP_JSON, "deserializeState", state.data, state.len));
    release(state);
    FpResult log = fp_export(engine, "exportReplayLog", id);
    assert(log.code == FP_OK);
    ok(fp_import(engine, FP_MSGPACK, "loadReplayLog", log.data, log.len));
    release(log);
    uint8_t *input = fp_buffer_alloc(1);
    assert(input);
    *input = 0x90; /* empty MessagePack array */
    FpResult packed = fp_get_engine_info(engine, FP_MSGPACK, input, 1);
    fp_buffer_free(input, 1);
    FpResult bad = fp_get_engine_info(engine, FP_JSON, NULL, 1);
    assert(bad.code == FP_INVALID);
    release(bad);
    fp_engine_free(engine);
    /* Returned data remains live after the engine has been freed. */
    assert(packed.code == FP_OK && packed.len > 1 && (packed.data[0] & 0xf0) == 0x80);
    release(packed);
    fp_engine_free(NULL);
    fp_buffer_free(NULL, 0);
    puts("C ABI transcript matched");
    return 0;
}
