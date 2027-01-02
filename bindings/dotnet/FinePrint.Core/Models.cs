// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.Json.Serialization;

namespace FinePrint;

/// <summary>Retains additional engine fields without losing integer precision.</summary>
public abstract record WireRecord
{
    [JsonExtensionData]
    public Dictionary<string, JsonElement> Extra { get; init; } = [];
}

/// <summary>Version and active database information from this engine.</summary>
public sealed record EngineInfo(string EngineVersion, string RulesBaseline, string DslSchemaVersion,
    string PrngAlgorithmId, string[] Extensions, Coverage CardCoverage) : WireRecord;

/// <summary>Counts of registered definitions by support status.</summary>
public sealed record Coverage(bool DatabaseLoaded, ulong CardsTotal, ulong Verified, ulong AutoParsed,
    ulong Partial, ulong Unsupported, JsonElement Details);

/// <summary>A definition that the engine rejected.</summary>
public sealed record Rejection(string CardDefId, string Reason);

/// <summary>Accepted and rejected definitions with aggregate coverage.</summary>
public sealed record RegistrationReport(string[] Accepted, Rejection[] Rejected, Coverage Coverage) : WireRecord;

/// <summary>Choices for a stepwise database import. A receipt comes from an earlier import of the
/// same file on this device, never from beside the file.</summary>
public sealed record ImportOptions(
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] string? Receipt = null,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] uint? Threads = null,
    bool OmitAccepted = false);

/// <summary>Progress of a database import: bytes in VERIFY, cards in the other steps. The report and
/// the receipt come with DONE.</summary>
public sealed record ImportStep(string Step, ulong Done, ulong Total, string[] Steps,
    RegistrationReport? Report, string? Receipt, UpdateSummary? Update = null, SetAsideCard[]? SetAside = null) : WireRecord;

/// <summary>What a card update changed: definitions replaced, cards added, definitions the database had
/// already, and cards that keep a definition unknown to the update.</summary>
public sealed record UpdateSummary(ulong Replaced, ulong Added, ulong Current, ulong Kept) : WireRecord;

/// <summary>A card that this engine can't use as it is in the file. It is registered by name, unsupported
/// and without abilities.</summary>
public sealed record SetAsideCard(string CardDefId, string Reason) : WireRecord;

/// <summary>Support evidence and limitations for a definition.</summary>
public sealed record SupportEntry(string CardDefId, string Status, string[] KnownGaps, JsonElement[] Residue,
    string[] Lints, string[] Faults, bool Stale) : WireRecord;

/// <summary>Copies of one definition in a deck.</summary>
public sealed record DeckEntry(string CardDefId, uint Count);

/// <summary>A submitted main deck and sideboard.</summary>
public sealed record Deck(DeckEntry[] Main, DeckEntry[] Sideboard,
    [property: JsonIgnore(Condition = JsonIgnoreCondition.WhenWritingNull)] string[]? CommandZone = null);

/// <summary>A validation result including diagnostics from the format.</summary>
public sealed record DeckValidation(bool Valid, JsonElement[] Errors, JsonElement[] Warnings);

/// <summary>Format configuration and decks in seat order.</summary>
public sealed record MatchConfig(JsonObject Format, Deck[] Decks, ulong? StartingPlayer = null);

/// <summary>Per-seat information in the requested projection.</summary>
public sealed record PlayerView(string PlayerId, long Life, bool InGame, ulong HandCount, ulong LibraryCount,
    ulong? LandsPlayedThisTurn, long LandPlaysAllowed, ManaUnit[] ManaPool) : WireRecord;

/// <summary>One group of usable mana.</summary>
public sealed record ManaUnit(string Color, ulong Amount, string[] Restrictions) : WireRecord;

/// <summary>Characteristics after rule and layer evaluation.</summary>
public sealed record Characteristics(string? Name, string? ManaCost, string[] CardTypes, string[] Colors,
    long? Power, long? Toughness, JsonElement[] Abilities) : WireRecord;

/// <summary>Visible flags on a permanent.</summary>
public sealed record CardStatus(bool Tapped, bool FaceDown, bool Flipped, bool PhasedOut);

/// <summary>A visible object or an opaque slot. Hidden slots carry no object identity.</summary>
public sealed record CardView(string? ObjectId, string? CardDefId, string? OwnerId, string? ControllerId,
    string? SlotId, bool Hidden, Characteristics? EvaluatedCharacteristics, CardStatus? Status,
    ulong MarkedDamage, bool SummoningSick) : WireRecord
{
    /// <summary>What was announced for an entry of the stack, if the viewer may know its source.</summary>
    public Announcement? Announcement { get; init; }
}

/// <summary>The ability (null for a spell), chosen mode ids and targets announced on the stack.</summary>
public sealed record Announcement(string? AbilityId, string[] Modes, AnnouncedTarget[] Targets) : WireRecord;

/// <summary>A target and its slot.</summary>
public sealed record AnnouncedTarget(uint Slot, ObjectOrPlayer Target) : WireRecord;

/// <summary>Kind is OBJECT or PLAYER. The id is null when the viewer can't see the object.</summary>
public sealed record ObjectOrPlayer(string Kind, string? Id) : WireRecord;

/// <summary>Libraries are summaries for players and arrays of cards for the trusted host.</summary>
public sealed record Zones(CardView[] Battlefield, CardView[] Stack, Dictionary<string, CardView[]> Hands,
    Dictionary<string, JsonElement> Libraries, Dictionary<string, CardView[]> Graveyards,
    CardView[] Exile, CardView[] Command) : WireRecord;

/// <summary>Public turn position and priority.</summary>
public sealed record TurnInfo(ulong TurnNumber, string? ActivePlayerId, string? PriorityPlayerId,
    string? Phase, string? Step, string? DayNight) : WireRecord;

/// <summary>Snapshot for a player, spectator or trusted host.</summary>
public sealed record GameView(string MatchId, ulong StateVersion, string StateHash, string RulesBaseline,
    bool Sandboxed, string? ViewerId, PlayerView[] Players, TurnInfo TurnInfo, Zones Zones) : WireRecord;

/// <summary>Discriminator for each type of pending decision.</summary>
public enum ChoiceType
{
    PriorityAction, ChooseModes, ChooseCostsAndX, ChooseTargets, DivideValue, PayManaAndCosts,
    DeclareAttackers, DeclareBlockers, OrderSimultaneousTriggers, ChooseOptionalTrigger,
    ChooseReplacementEffect, SelectObjectsFromZone, OrderCards, ChoosePlayer, ChooseOptionOrValue,
    ChooseCardName, ChooseUntapSet, ShortcutResponse, MulliganDecision, PregameAction
}

/// <summary>Reason for a choice, including its source when disclosed.</summary>
public sealed record ChoiceReason(string Cr, ulong? Source);

/// <summary>Limits and legal choices. Interpret Payload using ChoiceType. Only show this to Chooser.</summary>
public sealed record PendingChoice(ulong RequestId, ulong Chooser, ChoiceType ChoiceType, long Min, long Max,
    bool Hidden, ulong[] RevealTo, ChoiceReason Reason, JsonElement Options, JsonElement Payload,
    JsonElement DefaultOnTimeout)
{
    /// <summary>Build a response addressed to this request using its wire schema.</summary>
    public PlayerAction Answer<T>(T response) => new(RequestId, JsonSerializer.SerializeToElement(response));
}

/// <summary>A response to one specific request.</summary>
public sealed record PlayerAction(ulong RequestId, JsonElement Response);

/// <summary>Public event details. The Type determines which fields apply.</summary>
public sealed record GameEvent(string Type, ulong? Player, long? Amount, long? Delta, bool? Combat,
    string? Phase, string? Step) : WireRecord;

/// <summary>A viewer-specific notification. Nullable identifiers may be withheld.</summary>
public sealed record DomainEvent(string Type, string? PlayerId, string? ObjectId, string? SourceId,
    string? ControllerId) : WireRecord
{
    /// <summary>For a spell or ability put on the stack: what was announced, null when withheld.</summary>
    public Announcement? Announcement { get; init; }

    /// <summary>DieRolledEvent: the number of sides.</summary>
    public long? Sides { get; init; }

    /// <summary>DieRolledEvent: the face that came up.</summary>
    public long? Natural { get; init; }

    /// <summary>DieRolledEvent: the result after modifiers.</summary>
    public long? Result { get; init; }

    /// <summary>CoinFlippedEvent: whether it came up heads.</summary>
    public bool? Heads { get; init; }

    /// <summary>CoinFlippedEvent: whether the player won the flip.</summary>
    public bool? Won { get; init; }

    /// <summary>VoteCastEvent: the player or object voted for, null for a word or a secret vote.</summary>
    public string? TargetId { get; init; }

    /// <summary>VoteCastEvent: the word voted for, null for a player, an object or a secret vote.</summary>
    public string? Label { get; init; }
}

/// <summary>Terminal result in seat identifiers.</summary>
public sealed record GameOver(ulong[] Winners, ulong[] Losers, string Reason);

/// <summary>Events, a potential next decision and terminal outcome.</summary>
public sealed record StepResult(GameEvent[] Events, PendingChoice? Pending, GameOver? GameOver) : WireRecord
{
    /// <summary>Events projected for the actor. Use GetDomainEvents for any other viewer.</summary>
    public DomainEvent[] DomainEvents { get; init; } = [];
}

/// <summary>Replay restoration, including any definition drift.</summary>
public sealed record ReplayResult(ulong? Session, string? StateHash, ulong AppliedActions, string[] Drift)
{
    /// <summary>Ids, ascending, of tokens and copies that the log pins but the replayed prefix has
    /// not created yet, so nothing confirms their hashes. Empty after a full replay and on drift.</summary>
    public string[] UnconfirmedDefinitions { get; init; } = [];

    /// <summary>Ids, ascending, of definitions that the replayed match made but no longer has, such
    /// as tokens of a finished subgame, and that the log does not pin. Only older logs have them.
    /// Empty on drift.</summary>
    public string[] UnpinnedDefinitions { get; init; } = [];
}

/// <summary>Visible object and the layer and rule contributions to it.</summary>
public sealed record ObjectBreakdown(CardView Object, JsonElement[] Layers, JsonElement[] Rules) : WireRecord;

/// <summary>The permissions and failures for a proposed response.</summary>
public sealed record LegalityExplanation(bool Legal, ChoiceType Required, JsonElement[] Permissions,
    JsonElement[] Failures, bool Redacted, bool InvalidChoice) : WireRecord;

/// <summary>A proposed sequence of activations with the corresponding payment plan.</summary>
public sealed record ManaSolution(JsonElement[] Activations, JsonElement[] Produced, JsonElement Plan);
