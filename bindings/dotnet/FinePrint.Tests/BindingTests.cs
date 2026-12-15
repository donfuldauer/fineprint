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

    [Fact]
    public void FullMatchWithPrivateViewsAndReplay()
    {
        using IRulesEngine e = new RulesEngine();
        var cards = new[] { "mana_land_green.json", "vanilla_green_2_2.json" }
            .Select(file => JsonSerializer.Deserialize<JsonElement>(
                File.ReadAllBytes(Path.Combine(AppContext.BaseDirectory, file)))).ToArray();
        var accepted = e.RegisterCardDefinitions(cards).Accepted;
        Assert.Equal(2, accepted.Length);
        Assert.Empty(e.RegisterCardOverrides([]).Rejected);
        Assert.Equal(2, e.GetCardSupportReport().Length);
        Assert.Single(e.GetCardSupportReport(new() { ["cardDefId"] = accepted[0] }));
        Assert.NotNull(e.GetCardDefinition(accepted[1]));
        var format = e.GetFormats()[0];
        format["banlistRef"] = null;
        format["deck"]!["minMain"] = 8;
        format["startingLife"] = 2;
        format["startingHandSize"] = 5;
        var deck = new Deck(accepted.Select(id => new DeckEntry(id, 4)).ToArray(), []);
        Assert.True(e.ValidateDeck(deck, format).Valid);
        var s = e.CreateMatch(new(format, [deck, deck]), ulong.MaxValue);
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
