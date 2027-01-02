// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

using System.Text.Json;
using System.Text.Json.Nodes;
using Xunit;

namespace FinePrint.Tests;

/// <summary>REQ-NFR-002. Exercise the installed native ABI through the managed facade.</summary>
public class BindingTests
{
    [Fact]
    public void HandlesAndErrors()
    {
        using IRulesEngine e = new RulesEngine();
        Assert.False(e.GetEngineInfo().CardCoverage.DatabaseLoaded);
        Assert.Null(e.GetCardDefinition("test.absent"));
        Assert.Throws<EngineException>(() => e.RegisterCardDatabase([0, 1]));
        Assert.Throws<EngineException>(() => e.BeginCardDatabase([0, 1]));
        Assert.Throws<EngineException>(() => e.ContinueCardDatabase(1));
        Assert.Throws<EngineException>(() => e.UpdateCardDatabase([0, 1]));
        Assert.Throws<EngineException>(() => e.PendingCardDatabase());
        e.CancelCardDatabase();
        var err = Assert.Throws<EngineException>(() => e.GetPlayers(ulong.MaxValue));
        Assert.NotEqual(0, err.Code);
        Assert.Throws<EngineException>(() => e.ExecuteSandboxCommand(0, new()));
        Assert.Throws<EngineException>(() => e.ProposeShortcut(0, 1, new()));
        Assert.Throws<EngineException>(() => e.RegisterBanList(new()));
        Assert.Throws<EngineException>(() => e.DeserializeState([]));
        e.Dispose();
        e.Dispose();
        Assert.Throws<ObjectDisposedException>(() => e.GetFormats());
        Assert.Throws<ObjectDisposedException>(() => e.SerializeState(1));
    }

    private static ulong CreateMatch(IRulesEngine e)
    {
        var cards = new[] { "mana_land_green.json", "vanilla_green_2_2.json" }
            .Select(file => JsonSerializer.Deserialize<JsonElement>(
                File.ReadAllBytes(Path.Combine(AppContext.BaseDirectory, file)))).ToArray();
        var accepted = e.RegisterCardDefinitions(cards).Accepted;
        Assert.Equal(2, accepted.Length);
        Assert.Empty(e.RegisterCardOverrides([]).Rejected);
        Assert.Equal(2, e.GetCardSupportReport().Length);
        Assert.Single(e.GetCardSupportReport(new() { ["cardDefId"] = accepted[0] }));
        Assert.NotNull(e.GetCardDefinition(accepted[1]));
        Assert.Equal(2, e.GetCardCatalog()["cards"]!.AsObject().Count);
        var format = e.GetFormats()[0];
        format["banlistRef"] = null;
        format["deck"]!["minMain"] = 8;
        format["startingLife"] = 2;
        format["startingHandSize"] = 5;
        var deck = new Deck(accepted.Select(id => new DeckEntry(id, 4)).ToArray(), []);
        Assert.True(e.ValidateDeck(deck, format).Valid);
        return e.CreateMatch(new(format, [deck, deck]), ulong.MaxValue);
    }

    /// <summary>REQ-NFR-002, REQ-API-002/003/004. Drive live commands via the packaged ABI.</summary>
    [Fact]
    public void ForkShortcutAndSandbox()
    {
        using IRulesEngine e = new RulesEngine();
        var original = CreateMatch(e);
        var prior = e.GetCardSupportReport().ToDictionary(card => card.CardDefId, _ => 4);
        var fork = e.ForkMatch(original, new()
        {
            ["determinizeFor"] = "PLAYER_1",
            ["forkSalt"] = ulong.MaxValue,
            ["unknownCardPrior"] = JsonSerializer.SerializeToNode(new { lists = new { PLAYER_2 = prior } })
        });
        Assert.NotEqual(original, fork);
        Assert.NotNull(e.DemoBotStep(fork, ulong.MaxValue).Pending);

        var s = e.ForkMatch(original);
        var q = Assert.IsType<PendingChoice>(e.GetPendingChoice(s));
        for (var i = 0; i < 10 && q.ChoiceType != ChoiceType.PriorityAction; i++)
            q = Assert.IsType<PendingChoice>(e.SubmitAction(s, q.Chooser, q.Answer(q.DefaultOnTimeout)).Pending);
        Assert.Equal(ChoiceType.PriorityAction, q.ChoiceType);
        var proposal = new JsonObject
        {
            ["sequence"] = new JsonArray(new JsonObject { ["player"] = q.Chooser, ["response"] = "passPriority" })
        };
        var reply = Assert.IsType<PendingChoice>(e.ProposeShortcut(s, q.Chooser, proposal).Pending);
        Assert.Equal(ChoiceType.ShortcutResponse, reply.ChoiceType);
        Assert.NotEqual(q.Chooser, reply.Chooser);
        var accepted = e.SubmitAction(s, reply.Chooser, reply.Answer("accept"));
        Assert.Contains(accepted.DomainEvents, ev => ev.Type == "ShortcutAppliedEvent");
        Assert.Contains(e.GetDomainEvents(s), ev => ev.Type == "ShortcutAppliedEvent");
        e.ExecuteSandboxCommand(s, JsonNode.Parse("""
            {"command":{"MutatePlayer":{"player":1,"mutations":[{"SetLife":10}]}},"runSbaAndTriggersAfter":true}
            """)!.AsObject());
        Assert.True(e.GetPlayerView(s).Sandboxed);
        Assert.Equal(10, e.GetPlayerView(s).Players[0].Life);
        Assert.False(e.GetPlayerView(original).Sandboxed);
        Assert.Equal(2, e.GetPlayerView(original).Players[0].Life);
    }

    [Fact]
    public void FullMatchWithPrivateViewsAndReplay()
    {
        using IRulesEngine e = new RulesEngine();
        var s = CreateMatch(e);
        Assert.Equal(new ulong[] { 1, 2 }, e.GetPlayers(s));
        var q = Assert.IsType<PendingChoice>(e.GetPendingChoice(s));
        Assert.Equal(ChoiceType.MulliganDecision, q.ChoiceType);
        var view = e.GetPlayerView(s, q.Chooser);
        var id = view.Zones.Hands[view.ViewerId!][0].ObjectId!;
        Assert.All(e.GetPlayerView(s).Zones.Hands.Values.SelectMany(h => h), c => Assert.True(c.Hidden));
        Assert.Equal(id, e.InspectObject(s, id, q.Chooser)!.Object.ObjectId);
        Assert.Null(e.InspectObject(s, id));
        Assert.Equal(2, e.GetOmniscientState(s).Players.Length);
        Assert.Empty(e.PreviewAutoTap(s, q.Chooser, new() { ["generic"] = 1 }));
        var action = q.Answer(q.DefaultOnTimeout);
        Assert.True(e.ExplainLegality(s, q.Chooser, action).Legal);
        e.SetPlayerYields(s, q.Chooser, new() { ["autoPassUntil"] = null });
        var fork = e.ForkMatch(s);
        var restored = e.DeserializeState(e.SerializeState(fork));
        Assert.NotNull(e.SubmitTimeout(restored, q.Chooser).Pending);
        Assert.NotNull(e.Concede(fork, 1).GameOver);
        Assert.Null(e.GetGameOver(s));
        var step = e.SubmitAction(s, q.Chooser, action);
        var events = 0;
        for (var i = 0; i < 512 && step.GameOver is null; i++)
        {
            step = e.BotStep(s, ulong.MaxValue);
            events += step.Events.Length;
        }
        Assert.True(events > 0);
        Assert.NotNull(step.GameOver);
        Assert.Null(e.GetPendingChoice(s));
        var replay = e.ExportReplayLog(s);
        Assert.Empty(e.LoadReplayLog(replay, 1).Drift);
        Assert.Equal(e.GetPlayerView(s).StateHash, e.LoadReplayLog(replay).StateHash);
    }
}
