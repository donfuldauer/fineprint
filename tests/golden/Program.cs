// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

// REQ-NFR-003. Use the typed .NET API with the same files as the C caller.
using FinePrint;
using System.Text.Json;

using var engine = new RulesEngine();
var cards = JsonSerializer.Deserialize<JsonElement[][]>(File.ReadAllBytes(args[0])).Single();
Console.WriteLine(JsonSerializer.Serialize(engine.RegisterCardDefinitions(cards), JsonSerializerOptions.Web));
var result = engine.LoadReplayLog(File.ReadAllBytes(args[1]));
Console.WriteLine(JsonSerializer.Serialize(result, JsonSerializerOptions.Web));
Console.WriteLine(JsonSerializer.Serialize(engine.GetGameOver(result.Session!.Value), JsonSerializerOptions.Web));
