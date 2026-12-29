/* This Source Code Form is subject to the terms of the Mozilla Public License,
 * v. 2.0. If a copy of the MPL was not distributed with this file, You can
 * obtain one at https://mozilla.org/MPL/2.0/. */

#include "fineprint.h"
#include "yyjson.h"
#include <errno.h>
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifdef _WIN32
#include <io.h>
#include <windows.h>
static int interactive(void) {
  DWORD mode;
  HANDLE output = GetStdHandle(STD_OUTPUT_HANDLE);
  return _isatty(0) && _isatty(1) && GetConsoleMode(output, &mode) &&
         SetConsoleMode(output, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
}
#else
#include <unistd.h>
#define interactive() (isatty(0) && isatty(1))
#endif

typedef yyjson_val Value;
typedef yyjson_doc Doc;
#define get yyjson_obj_get
#define root yyjson_doc_get_root
#define number yyjson_get_uint
#define string yyjson_get_str
#define CLEAR "\033[2J\033[3J\033[H"

static _Noreturn void fail(const char *reason) {
  fprintf(stderr, "%s\n", reason);
  exit(EXIT_FAILURE);
}

// The string of a required field: never null.
static const char *required(Value *v) {
  const char *value = string(v);
  if (!value)
    fail("Missing text field");
  return value;
}

// A request written by yyjson, which returns null when out of memory.
static char *written(char *json) {
  if (!json)
    fail("Cannot write request");
  return json;
}

static Doc *decode(FpResult result, int retry) {
  Doc *doc = NULL;
  if (result.code == FP_OK) {
    doc = yyjson_read((char *)result.data, result.len, 0);
  } else {
    fwrite(result.data, 1, result.len, stderr);
    fputc('\n', stderr);
  }
  fp_buffer_free(result.data, result.len);
  if (!doc &&
      !(retry && (result.code == FP_ENGINE_ERROR || result.code == FP_DECODE)))
    fail("ABI request failed");
  return doc;
}

static Doc *call(FpEngine *engine, const char *method, const char *args) {
  return decode(
      fp_call(engine, FP_JSON, method, (const uint8_t *)args, strlen(args)), 0);
}

static void show(const char *label, Value *v) {
  char *json = yyjson_val_write(v, 0, NULL);
  if (!json)
    fail("Missing field");
  printf("%s%s\n", label, json);
  free(json);
}

static void database(FpEngine *engine, const char *path) {
  FILE *file = fopen(path, "rb");
  if (!file || fseek(file, 0, SEEK_END))
    fail("Cannot open database");
  long n = ftell(file);
  if (n <= 0 || n > FP_MAX_INPUT)
    fail("Invalid database size");
  rewind(file);
  uint8_t *buf = malloc((size_t)n);
  if (!buf || fread(buf, 1, (size_t)n, file) != (size_t)n)
    fail("Cannot read database");
  fclose(file);
  Doc *report = decode(
      fp_import(engine, FP_JSON, "registerCardDatabase", buf, (size_t)n), 0);
  free(buf);
  if (yyjson_arr_size(get(root(report), "rejected")))
    fail("Database entries rejected");
  yyjson_doc_free(report);
}

static uint64_t start(FpEngine *engine, const char *pack, const char *mode,
                      uint64_t seed, size_t requested, size_t *count) {
  Doc *input = yyjson_read_file(pack, 0, NULL, NULL);
  if (!input)
    fail("Invalid deck file");
  if (!mode)
    mode = required(get(root(input), "formatId"));
  Doc *formats = call(engine, "getFormats", "[]");
  size_t i, n;
  Value *v;
  yyjson_mut_doc *d = yyjson_mut_doc_new(NULL);
  yyjson_mut_val *format = NULL;
  uint64_t min_players = 0, max_players = 0;
  yyjson_arr_foreach(root(formats), i, n, v) {
    if (!strcmp(mode, required(get(v, "formatId")))) {
      format = yyjson_val_mut_copy(d, v);
      min_players = number(get(get(v, "players"), "min"));
      max_players = number(get(get(v, "players"), "max"));
    }
  }
  if (!format)
    fail("Unknown format (see --list)");
  // Local unranked demo, no external tournament ban list.
  yyjson_mut_obj_remove_key(format, "banlistRef");
  yyjson_mut_obj_add_null(d, format, "banlistRef");
  yyjson_mut_val *decks = yyjson_mut_arr(d);
  Value *seats = get(get(root(input), "byFormat"), mode);
  if (!seats)
    seats = get(root(input), "decks");
  size_t available = yyjson_arr_size(seats);
  *count = requested ? requested : available;
  if (!available || *count < min_players || *count > max_players || *count > 64)
    fail("Invalid player count for this format");
  for (i = 0; i < *count; i++) {
    v = yyjson_arr_get(seats, i % available);
    Value *deck = get(v, "deck");
    if (!yyjson_is_obj(deck))
      fail("Missing deck");
    yyjson_mut_val *validation = yyjson_mut_arr(d);
    yyjson_mut_arr_append(validation, yyjson_val_mut_copy(d, deck));
    yyjson_mut_arr_append(validation, yyjson_mut_val_mut_copy(d, format));
    char *args = written(yyjson_mut_val_write(validation, 0, NULL));
    Doc *check = call(engine, "validateDeck", args);
    free(args);
    if (!yyjson_get_bool(get(root(check), "valid")))
      fail("Invalid deck");
    yyjson_doc_free(check);
    yyjson_mut_arr_append(decks, yyjson_val_mut_copy(d, deck));
  }
  yyjson_mut_val *config = yyjson_mut_obj(d), *args = yyjson_mut_arr(d);
  yyjson_mut_obj_add_val(d, config, "format", format);
  yyjson_mut_obj_add_val(d, config, "decks", decks);
  yyjson_mut_arr_append(args, config);
  yyjson_mut_arr_add_uint(d, args, seed);
  char *request = written(yyjson_mut_val_write(args, 0, NULL));
  Doc *response = call(engine, "createMatch", request);
  uint64_t session = number(root(response));
  free(request);
  yyjson_doc_free(response);
  yyjson_doc_free(input);
  yyjson_doc_free(formats);
  yyjson_mut_doc_free(d);
  return session;
}

// Independent C policy (REQ-NFR-002). Select a priority action or the
// engine's legal default, falling back to the default on a rejected action.
static Value *sample(Value *q, uint64_t *rng) {
  Value *options = get(get(q, "payload"), "actions");
  size_t n = yyjson_arr_size(options);
  *rng = *rng * UINT64_C(6364136223846793005) + UINT64_C(1442695040888963407);
  size_t index = (size_t)(*rng >> 32) % (n + 1);
  return index < n ? yyjson_arr_get(options, index)
                   : get(q, "defaultOnTimeout");
}

static void read_line(char *line, int len) {
  fflush(stdout);
  if (!fgets(line, len, stdin) || !strchr(line, '\n'))
    fail("Missing or too long response");
  line[strcspn(line, "\r\n")] = 0;
}

static Doc *decide(FpEngine *engine, uint64_t session, Value *q, int human,
                   uint64_t *rng) {
  uint64_t player = number(get(q, "chooser"));
  char args[128];
  snprintf(args, sizeof args, "[%" PRIu64 ",%" PRIu64 "]", session, player);
  if (human) {
    Doc *view = call(engine, "getPlayerView", args);
    show("Your view ", root(view));
    yyjson_doc_free(view);
    show("Choice ", q);
  }
  for (int attempt = 0; attempt < 2 || human; attempt++) {
    Value *answer = get(q, "defaultOnTimeout");
    Doc *input = NULL;
    if (human) {
      char line[8192];
      printf("Enter for default, JSON response or concede > ");
      read_line(line, sizeof line);
      if (!strcmp(line, "concede"))
        return call(engine, "concede", args);
      if (*line) {
        input = yyjson_read(line, strlen(line), 0);
        if (!input) {
          puts("Invalid JSON");
          continue;
        }
        answer = root(input);
      }
    } else if (!attempt)
      answer = sample(q, rng);
    char *json = yyjson_val_write(answer, 0, NULL);
    yyjson_doc_free(input);
    if (!json)
      fail("Missing answer");
    size_t size = strlen(json) + 160;
    char *request = malloc(size);
    if (!request)
      fail("Out of memory");
    snprintf(request, size,
             "[%" PRIu64 ",%" PRIu64 ",{\"requestId\":%" PRIu64
             ",\"response\":%s}]",
             session, player, number(get(q, "requestId")), json);
    free(json);
    Doc *result = decode(fp_call(engine, FP_JSON, "submitAction",
                                 (uint8_t *)request, strlen(request)),
                         1);
    free(request);
    if (result)
      return result;
  }
  fail("No legal response");
}

static uint64_t parse(const char *text) {
  char *rest;
  errno = 0;
  uint64_t value = strtoull(text, &rest, 10);
  if (errno || *rest || *text < '0' || *text > '9')
    fail("Expected unsigned integer");
  return value;
}

int main(int argc, char **argv) {
  const char *db = "target/demo/demo.fpdb", *pack = "target/demo/decks.json",
             *mode = NULL;
  char *selected = NULL;
  int random_policy = 0;
  size_t requested = 0;
  uint64_t seed = 42;
  FpEngine *engine = fp_engine_new();
  if (!engine)
    fail("Engine unavailable");
  for (int i = 1; i < argc; i++) {
    const char *key = argv[i];
    if (!strcmp(key, "--list")) {
      Doc *formats = call(engine, "getFormats", "[]");
      size_t j, n;
      Value *v;
      yyjson_arr_foreach(root(formats), j, n, v)
          puts(required(get(v, "formatId")));
      yyjson_doc_free(formats);
      fp_engine_free(engine);
      return 0;
    }
    if (!strcmp(key, "--random")) {
      random_policy = 1;
      continue;
    }
    if (++i == argc)
      fail("Missing argument");
    if (!strcmp(key, "--db"))
      db = argv[i];
    else if (!strcmp(key, "--decks"))
      pack = argv[i];
    else if (!strcmp(key, "--format"))
      mode = argv[i];
    else if (!strcmp(key, "--players")) {
      uint64_t value = parse(argv[i]);
      if (!value || value > 64)
        fail("Invalid player count");
      requested = (size_t)value;
    } else if (!strcmp(key, "--seed"))
      seed = parse(argv[i]);
    else if (!strcmp(key, "--human"))
      selected = argv[i];
    else
      fail("Unknown option");
  }
  database(engine, db);
  size_t count;
  uint64_t session = start(engine, pack, mode, seed, requested, &count),
           rng = ~seed;
  char args[128];
  snprintf(args, sizeof args, "[%" PRIu64 "]", session);
  Doc *players = call(engine, "getPlayers", args);
  int human[64] = {0}, humans = 0;
  if (selected && !strcmp(selected, "all")) {
    for (size_t i = 0; i < count; i++)
      human[i] = 1;
    humans = (int)count;
  } else if (selected) {
    for (char *p = strtok(selected, ","); p; p = strtok(NULL, ",")) {
      uint64_t seat = parse(p);
      if (!seat || seat > count || human[seat - 1])
        fail("Invalid seat");
      human[seat - 1] = 1;
      humans++;
    }
    if (!humans)
      fail("Missing seat");
  }
  if (humans > 1 && !interactive())
    fail("Shared play requires a private terminal");
  size_t viewer = count;
  Doc *step = call(engine, "getPendingChoice", args);
  Value *q = root(step);
  for (int turn = 0; turn < 100000; turn++) {
    if (!yyjson_is_obj(q))
      fail("Match stalled");
    size_t seat = 0;
    while (seat < count && number(yyjson_arr_get(root(players), seat)) !=
                               number(get(q, "chooser")))
      seat++;
    if (seat == count)
      fail("Missing chooser");
    if (humans > 1 && viewer != seat && viewer != count) {
      printf(CLEAR);
      viewer = count;
    }
    if (humans > 1 && human[seat] && viewer != seat) {
      char line[128];
      printf(CLEAR "Pass to seat %zu. Press Enter when ready > ", seat + 1);
      read_line(line, sizeof line);
      viewer = seat;
    }
    Doc *next;
    if (human[seat] || random_policy)
      next = decide(engine, session, q, human[seat], &rng);
    else {
      snprintf(args, sizeof args, "[%" PRIu64 ",%" PRIu64 "]", session, seed);
      next = call(engine, "demoBotStep", args);
    }
    yyjson_doc_free(step);
    step = next;
    size_t index, n;
    Value *event;
    yyjson_arr_foreach(get(root(step), "events"), index, n, event)
        show("Event ", event);
    Value *result = get(root(step), "gameOver");
    if (yyjson_is_obj(result)) {
      if (humans > 1)
        printf(CLEAR);
      show("Result ", result);
      snprintf(args, sizeof args, "[%" PRIu64 ",\"SPECTATOR\"]", session);
      Doc *view = call(engine, "getPlayerView", args);
      printf("Hash %s\n", required(get(root(view), "stateHash")));
      yyjson_doc_free(view);
      yyjson_doc_free(step);
      yyjson_doc_free(players);
      fp_engine_free(engine);
      return 0;
    }
    q = get(root(step), "pending");
  }
  fail("Match exceeded 100000 decisions");
}
