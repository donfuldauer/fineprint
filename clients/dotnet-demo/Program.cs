// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

using FinePrint;
using System.Text.Json;
using System.Text.Json.Nodes;

// REQ-NFR-002. Use precisely the seed stream and seat order of web_parity.
try
{
    if (args.Contains("--help"))
    {
        Console.WriteLine("FinePrint.Demo [--db FILE] [--decks FILE] [--seed UINT64] [--format ID] [--players N] [--human 1,2|all] [--list]");
        return 0;
    }
    var options = new Dictionary<string, string>();
    var list = false;
    for (int i = 0; i < args.Length; i++)
    {
        string name = args[i];
        if (name == "--list") { list = true; continue; }
        if (name is not ("--db" or "--decks" or "--seed" or "--format" or "--players" or "--human") || ++i >= args.Length)
            throw new ArgumentException($"Unknown option or missing argument for {name}. Try --help.");
        options.Add(name, args[i]);
    }
    using IRulesEngine engine = new RulesEngine();
    var formats = engine.GetFormats();
    if (list)
    {
        foreach (var f in formats)
            Console.WriteLine($"{f["formatId"]}  {f["players"]?["min"]}–{f["players"]?["max"]} players");
        return 0;
    }
    var seed = ulong.Parse(options.GetValueOrDefault("--seed", "42"));
    var path = options.GetValueOrDefault("--db", "target/demo/demo.fpdb");
    var decks = options.GetValueOrDefault("--decks", "target/demo/decks.json");
    var report = engine.RegisterCardDatabase(File.ReadAllBytes(path));
    if (report.Rejected.Length > 0)
        throw new InvalidDataException($"Database rejected {report.Rejected.Length} entries.");
    var pack = JsonNode.Parse(File.ReadAllBytes(decks)) ?? throw new InvalidDataException("Empty deck file.");
    var mode = options.GetValueOrDefault("--format") ?? pack["formatId"]?.GetValue<string>();
    var format = formats.SingleOrDefault(f => f["formatId"]?.GetValue<string>() == mode)
        ?? throw new InvalidDataException("Unknown format. Use --list for available presets.");
    // Same local, unranked policy as the web demo. No external ban list is supplied.
    format["banlistRef"] = null;
    var pool = (pack["byFormat"]?[mode!] ?? pack["decks"])?.AsArray() ?? throw new InvalidDataException("Missing decks.");
    var count = options.TryGetValue("--players", out var requested) ? int.Parse(requested) : pool.Count;
    if (pool.Count == 0 || count < format["players"]!["min"]!.GetValue<int>() || count > format["players"]!["max"]!.GetValue<int>())
        throw new ArgumentException("Invalid player count for this format.");
    var seats = Enumerable.Range(0, count).Select(i => pool[i % pool.Count])
        .Select(d => d?["deck"].Deserialize<Deck>(JsonSerializerOptions.Web) ?? throw new InvalidDataException("Missing deck."))
        .ToArray();
    foreach (var deck in seats)
    {
        var validation = engine.ValidateDeck(deck, format);
        if (!validation.Valid) throw new InvalidDataException(JsonSerializer.Serialize(validation.Errors));
    }
    var session = engine.CreateMatch(new(format, seats), seed);
    var players = engine.GetPlayers(session);
    var humans = new HashSet<ulong>();
    if (options.TryGetValue("--human", out var selected))
    {
        if (selected == "all") humans.UnionWith(players);
        else
        {
            foreach (var seat in selected.Split(','))
            {
                if (!int.TryParse(seat, out var index) || index < 1 || index > players.Length)
                    throw new ArgumentException($"Choose seat numbers from 1 to {players.Length}.");
                humans.Add(players[index - 1]);
            }
        }
    }
    if (humans.Count > 1 && (Console.IsInputRedirected || Console.IsOutputRedirected))
        throw new InvalidOperationException("Private seat handoff requires an interactive terminal.");
    ulong? viewer = null;
    var choice = engine.GetPendingChoice(session);
    for (int decisions = 1; decisions <= 100_000; decisions++)
    {
        if (choice is null) throw new InvalidDataException("Missing pending request.");
        bool human = humans.Contains(choice.Chooser);
        if (humans.Count > 1 && viewer != choice.Chooser)
        {
            Console.Clear();
            viewer = null;
            if (human)
            {
                Console.Write($"Pass to seat {Array.IndexOf(players, choice.Chooser) + 1}. Press Enter to view your hand. ");
                _ = Console.ReadLine() ?? throw new EndOfStreamException("Input closed.");
                viewer = choice.Chooser;
            }
        }
        var step = human ? Ask(engine, session, choice, seed) : engine.DemoBotStep(session, seed);
        foreach (var e in step.Events)
            Console.WriteLine(JsonSerializer.Serialize(e, JsonSerializerOptions.Web));
        if (step.GameOver is not null)
        {
            if (humans.Count > 1) Console.Clear();
            var hash = engine.GetPlayerView(session).StateHash;
            Console.WriteLine(JsonSerializer.Serialize(new { hash, decisions, result = step.GameOver, seed }, JsonSerializerOptions.Web));
            return 0;
        }
        choice = step.Pending;
    }
    throw new InvalidOperationException("Match did not finish within 100,000 decisions.");
}
catch (Exception error) when (error is EngineException or IOException or ArgumentException or JsonException
    or InvalidOperationException or FormatException or OverflowException or InvalidDataException)
{
    Console.Error.WriteLine(error.Message);
    return 1;
}

static StepResult Ask(IRulesEngine engine, ulong session, PendingChoice choice, ulong seed)
{
    var view = engine.GetPlayerView(session, choice.Chooser);
    Console.WriteLine($"Turn {view.TurnInfo.TurnNumber}  {view.TurnInfo.Phase}  {view.TurnInfo.Step}");
    foreach (var player in view.Players)
        Console.WriteLine($"{player.PlayerId}  Life {player.Life}  Hand {player.HandCount}  Library {player.LibraryCount}");
    void Show(string zone, CardView[] cards)
    {
        Console.WriteLine(zone);
        foreach (var card in cards)
            Console.WriteLine($"  {card.ObjectId}  {card.EvaluatedCharacteristics?.Name ?? card.CardDefId}  {card.ControllerId} {(card.Status?.Tapped == true ? "(tapped)" : "")}");
    }
    Show("Battlefield", view.Zones.Battlefield);
    Show("Stack", view.Zones.Stack);
    if (view.Zones.Command.Length > 0) Show("Command", view.Zones.Command);
    Show("Your hand", view.Zones.Hands[view.ViewerId!]);
    Console.WriteLine($"{view.ViewerId}  {choice.ChoiceType}  {choice.Min}–{choice.Max}");
    Console.WriteLine(choice.Payload);
    Console.WriteLine(choice.Options);
    var answers = new List<JsonElement> { choice.DefaultOnTimeout };
    if (choice.Payload.TryGetProperty("actions", out var actions)) answers.AddRange(actions.EnumerateArray());
    if (choice.ChoiceType == ChoiceType.MulliganDecision) answers.Add(JsonSerializer.SerializeToElement("takeMulligan"));
    if (choice.ChoiceType == ChoiceType.ChooseOptionalTrigger)
    {
        answers.Add(JsonSerializer.SerializeToElement("yes"));
        answers.Add(JsonSerializer.SerializeToElement("no"));
    }
    for (int i = 0; i < answers.Count; i++) Console.WriteLine($"[{i}] {answers[i].GetRawText()}");
    while (true)
    {
        Console.Write("Choose number, Enter for default, JSON response, bot, view, or concede > ");
        var input = Console.ReadLine()?.Trim() ?? throw new EndOfStreamException("Input closed.");
        if (input == "view") { Console.WriteLine(JsonSerializer.Serialize(view, JsonSerializerOptions.Web)); continue; }
        if (input == "concede") return engine.Concede(session, choice.Chooser);
        if (input == "bot") return engine.DemoBotStep(session, seed);
        try
        {
            var response = input == "" ? answers[0]
                : int.TryParse(input, out int n) && n >= 0 && n < answers.Count ? answers[n]
                : JsonSerializer.Deserialize<JsonElement>(input);
            return engine.SubmitAction(session, choice.Chooser, choice.Answer(response));
        }
        catch (EngineException ex) when (ex.Code is 2 or 3) { Console.WriteLine(ex.Message); }
        catch (JsonException) { Console.WriteLine("Invalid response. Enter a listed number or a JSON response."); }
    }
}
