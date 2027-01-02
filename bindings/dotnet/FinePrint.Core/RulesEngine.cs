// This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
// If a copy of the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.

using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.Json.Serialization;

namespace FinePrint;

/// <summary>A trusted local engine. Never send raw sessions, omniscient snapshots or other players' requests to a client.</summary>
public interface IRulesEngine : IDisposable
{
    /// <summary>Read engine versions and registered coverage.</summary>
    EngineInfo GetEngineInfo();
    /// <summary>List available format configurations.</summary>
    JsonObject[] GetFormats();
    /// <summary>Supply a versioned ban list.</summary>
    void RegisterBanList(JsonObject list);
    /// <summary>Register a compiled database.</summary>
    RegistrationReport RegisterCardDatabase(byte[] database);
    /// <summary>Start a database import that <see cref="ContinueCardDatabase"/> carries out in parts.
    /// Earlier cards stay registered until the step DONE.</summary>
    ImportStep BeginCardDatabase(byte[] database, ImportOptions? options = null);
    /// <summary>Put a card update into the database of an import that hasn't begun.</summary>
    ImportStep UpdateCardDatabase(byte[] update);
    /// <summary>The database of an import that hasn't begun, with its update: the file to keep.</summary>
    byte[] PendingCardDatabase();
    /// <summary>Work on up to this many cards, at least one, within the current step.</summary>
    ImportStep ContinueCardDatabase(uint budget);
    /// <summary>End an import without changing the registered cards.</summary>
    void CancelCardDatabase();
    /// <summary>Register individual DSL definitions.</summary>
    RegistrationReport RegisterCardDefinitions(JsonElement[] definitions);
    /// <summary>Look up a registered definition.</summary>
    JsonObject? GetCardDefinition(string cardDefId);
    /// <summary>Validate definition overrides and their supporting tests.</summary>
    RegistrationReport RegisterCardOverrides(JsonElement[] changes);
    /// <summary>Status and format legality of every registered card in a compact table.</summary>
    JsonObject GetCardCatalog();
    /// <summary>Filter definition support by identifier or status.</summary>
    SupportEntry[] GetCardSupportReport(JsonObject? filter = null);
    /// <summary>Validate one seat's deck against a format.</summary>
    DeckValidation ValidateDeck(Deck deck, JsonObject format);
    /// <summary>Start a seeded match with the requested seats.</summary>
    ulong CreateMatch(MatchConfig config, ulong seed);
    /// <summary>Fork a session, optionally with engine-specific determinization options.</summary>
    ulong ForkMatch(ulong session, JsonObject? options = null);
    /// <summary>Serialize a trusted session, including private data.</summary>
    byte[] SerializeState(ulong session);
    /// <summary>Restore a session and return its new local identifier.</summary>
    ulong DeserializeState(byte[] state);
    /// <summary>Export the session's replay log.</summary>
    byte[] ExportReplayLog(ulong session);
    /// <summary>Load a replay or a prefix and inspect drift.</summary>
    ReplayResult LoadReplayLog(byte[] replay, uint? index = null);
    /// <summary>List the players in seat order.</summary>
    ulong[] GetPlayers(ulong session);
    /// <summary>Read the terminal outcome, or null during a game.</summary>
    GameOver? GetGameOver(ulong session);
    /// <summary>Inspect a full snapshot for trusted debugging only.</summary>
    GameView GetOmniscientState(ulong session);
    /// <summary>Read the redacted state for one seat, or a spectator when player is null.</summary>
    GameView GetPlayerView(ulong session, ulong? player = null);
    /// <summary>Project the latest events for one player, or a spectator when null.</summary>
    DomainEvent[] GetDomainEvents(ulong session, ulong? player = null);
    /// <summary>Get the chooser's pending decision, if any.</summary>
    PendingChoice? GetPendingChoice(ulong session);
    /// <summary>Inspect an object as one player or a spectator.</summary>
    ObjectBreakdown? InspectObject(ulong session, string objectId, ulong? player = null);
    /// <summary>Explain the permissions or failures for a proposed response.</summary>
    LegalityExplanation ExplainLegality(ulong session, ulong player, PlayerAction action);
    /// <summary>Find possible mana payments for the current state.</summary>
    ManaSolution[] PreviewAutoTap(ulong session, ulong player, JsonObject cost);
    /// <summary>Submit a response for a particular pending request.</summary>
    StepResult SubmitAction(ulong session, ulong player, PlayerAction action);
    /// <summary>Have one seat concede.</summary>
    StepResult Concede(ulong session, ulong player);
    /// <summary>Apply the configured timeout policy.</summary>
    StepResult SubmitTimeout(ulong session, ulong player);
    /// <summary>Set auto-pass preferences for one seat.</summary>
    void SetPlayerYields(ulong session, ulong player, JsonObject yields);
    /// <summary>Propose a shortcut for the other players to consider. With "until": "END_OF_TURN", passes stop when the turn ends.</summary>
    StepResult ProposeShortcut(ulong session, ulong player, JsonObject proposal);
    /// <summary>Run a command in a sandbox session.</summary>
    StepResult ExecuteSandboxCommand(ulong session, JsonObject command);
    /// <summary>Ask the native seeded agent to answer the next request.</summary>
    StepResult BotStep(ulong session, ulong seed);
    /// <summary>Use the shared demo policy to answer the next request. Supply the original match seed.</summary>
    StepResult DemoBotStep(ulong session, ulong matchSeed);
}

/// <summary>One isolated, disposable native engine. Calls on the same engine are serialized.</summary>
public sealed class RulesEngine : IRulesEngine
{
    private static readonly JsonSerializerOptions Json = new(JsonSerializerDefaults.Web)
    {
        Converters = { new JsonStringEnumConverter<ChoiceType>(JsonNamingPolicy.SnakeCaseUpper, false) }
    };

    private const uint JsonEncoding = 1;
    private readonly Lock gate = new();
    private readonly EngineHandle handle = Native.New();

    /// <summary>Allocate a new native engine with an empty session table.</summary>
    public RulesEngine()
    {
        if (handle.IsInvalid)
            throw new EngineException(4, "Native engine initialization failed.");
    }

    /// <inheritdoc/>
    public void Dispose()
    {
        lock (gate)
            handle.Dispose();
    }

    private T Call<T>(string method, params object?[] args) =>
        Invoke<T>(method, JsonSerializer.SerializeToUtf8Bytes(args, Json), false);

    private T Invoke<T>(string method, byte[] data, bool binary = true)
    {
        ArgumentNullException.ThrowIfNull(data);
        lock (gate)
        {
            ObjectDisposedException.ThrowIf(handle.IsClosed, this);
            var result = binary
                ? Native.Import(handle, JsonEncoding, method, data, (nuint)data.Length)
                : Native.Call(handle, JsonEncoding, method, data, (nuint)data.Length);
            return JsonSerializer.Deserialize<T>(result.Take(), Json)!;
        }
    }

    private byte[] Export(string method, ulong session)
    {
        lock (gate)
        {
            ObjectDisposedException.ThrowIf(handle.IsClosed, this);
            return Native.Export(handle, method, session).Take();
        }
    }

    private static object Viewer(ulong? player) => player.HasValue ? player.Value : "SPECTATOR";

    /// <inheritdoc/>
    public EngineInfo GetEngineInfo() => Call<EngineInfo>("getEngineInfo");
    /// <inheritdoc/>
    public JsonObject[] GetFormats() => Call<JsonObject[]>("getFormats");
    /// <inheritdoc/>
    public void RegisterBanList(JsonObject list) => Call<JsonElement>("registerBanList", list);
    /// <inheritdoc/>
    public RegistrationReport RegisterCardDatabase(byte[] database) => Invoke<RegistrationReport>("registerCardDatabase", database);
    /// <inheritdoc/>
    public ImportStep BeginCardDatabase(byte[] database, ImportOptions? options = null)
    {
        lock (gate)
        {
            Invoke<ImportStep>("beginCardDatabase", database);
            return Call<ImportStep>("configureCardDatabase", options ?? new ImportOptions());
        }
    }
    /// <inheritdoc/>
    public ImportStep UpdateCardDatabase(byte[] update) => Invoke<ImportStep>("updateCardDatabase", update);
    /// <inheritdoc/>
    public byte[] PendingCardDatabase() => Export("cardDatabase", 0);
    /// <inheritdoc/>
    public ImportStep ContinueCardDatabase(uint budget) => Call<ImportStep>("continueCardDatabase", budget);
    /// <inheritdoc/>
    public void CancelCardDatabase() => Call<JsonElement>("cancelCardDatabase");
    /// <inheritdoc/>
    public RegistrationReport RegisterCardDefinitions(JsonElement[] definitions) => Call<RegistrationReport>("registerCardDefinitions", definitions);
    /// <inheritdoc/>
    public JsonObject? GetCardDefinition(string cardDefId) => Call<JsonObject?>("getCardDefinition", cardDefId);
    /// <inheritdoc/>
    public RegistrationReport RegisterCardOverrides(JsonElement[] changes) => Call<RegistrationReport>("registerCardOverrides", changes);
    /// <inheritdoc/>
    public JsonObject GetCardCatalog() => Call<JsonObject>("getCardCatalog");
    /// <inheritdoc/>
    public SupportEntry[] GetCardSupportReport(JsonObject? filter = null) => Call<SupportEntry[]>("getCardSupportReport", filter);
    /// <inheritdoc/>
    public DeckValidation ValidateDeck(Deck deck, JsonObject format) => Call<DeckValidation>("validateDeck", deck, format);
    /// <inheritdoc/>
    public ulong CreateMatch(MatchConfig config, ulong seed) => Call<ulong>("createMatch", config, seed);
    /// <inheritdoc/>
    public ulong ForkMatch(ulong session, JsonObject? options = null) => Call<ulong>("forkMatch", session, options);
    /// <inheritdoc/>
    public byte[] SerializeState(ulong session) => Export("serializeState", session);
    /// <inheritdoc/>
    public ulong DeserializeState(byte[] state) => Invoke<ulong>("deserializeState", state);
    /// <inheritdoc/>
    public byte[] ExportReplayLog(ulong session) => Export("exportReplayLog", session);
    /// <inheritdoc/>
    public ReplayResult LoadReplayLog(byte[] replay, uint? index = null) => index.HasValue
        ? Call<ReplayResult>("loadReplayLog", Array.ConvertAll(replay, b => (int)b), index)
        : Invoke<ReplayResult>("loadReplayLog", replay);
    /// <inheritdoc/>
    public ulong[] GetPlayers(ulong session) => Call<ulong[]>("getPlayers", session);
    /// <inheritdoc/>
    public GameOver? GetGameOver(ulong session) => Call<GameOver?>("getGameOver", session);
    /// <inheritdoc/>
    public GameView GetOmniscientState(ulong session) => Call<GameView>("getOmniscientState", session);
    /// <inheritdoc/>
    public GameView GetPlayerView(ulong session, ulong? player = null) => Call<GameView>("getPlayerView", session, Viewer(player));
    /// <inheritdoc/>
    public DomainEvent[] GetDomainEvents(ulong session, ulong? player = null) =>
        Call<DomainEvent[]>("getDomainEvents", session, Viewer(player));
    /// <inheritdoc/>
    public PendingChoice? GetPendingChoice(ulong session) => Call<PendingChoice?>("getPendingChoice", session);
    /// <inheritdoc/>
    public ObjectBreakdown? InspectObject(ulong session, string objectId, ulong? player = null) =>
        Call<ObjectBreakdown?>("inspectObject", session, objectId, Viewer(player));
    /// <inheritdoc/>
    public LegalityExplanation ExplainLegality(ulong session, ulong player, PlayerAction action) =>
        Call<LegalityExplanation>("explainLegality", session, player, action);
    /// <inheritdoc/>
    public ManaSolution[] PreviewAutoTap(ulong session, ulong player, JsonObject cost) => Call<ManaSolution[]>("previewAutoTap", session, player, cost);
    /// <inheritdoc/>
    public StepResult SubmitAction(ulong session, ulong player, PlayerAction action) => Call<StepResult>("submitAction", session, player, action);
    /// <inheritdoc/>
    public StepResult Concede(ulong session, ulong player) => Call<StepResult>("concede", session, player);
    /// <inheritdoc/>
    public StepResult SubmitTimeout(ulong session, ulong player) => Call<StepResult>("submitTimeout", session, player);
    /// <inheritdoc/>
    public void SetPlayerYields(ulong session, ulong player, JsonObject yields) => Call<JsonElement>("setPlayerYields", session, player, yields);
    /// <inheritdoc/>
    public StepResult ProposeShortcut(ulong session, ulong player, JsonObject proposal) => Call<StepResult>("proposeShortcut", session, player, proposal);
    /// <inheritdoc/>
    public StepResult ExecuteSandboxCommand(ulong session, JsonObject command) => Call<StepResult>("executeSandboxCommand", session, command);
    /// <inheritdoc/>
    public StepResult BotStep(ulong session, ulong seed) => Call<StepResult>("botStep", session, seed);
    /// <inheritdoc/>
    public StepResult DemoBotStep(ulong session, ulong matchSeed) => Call<StepResult>("demoBotStep", session, matchSeed);
}
