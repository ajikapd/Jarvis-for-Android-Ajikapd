package com.jarvis.brain

import com.jarvis.core.common.DefaultToolExecutor
import com.jarvis.core.common.RiskBasedPolicy
import com.jarvis.core.common.Tool
import com.jarvis.core.common.ToolRegistry
import com.jarvis.core.common.model.ConfidenceLevel
import com.jarvis.core.common.model.ConversationContext
import com.jarvis.core.common.model.Intent
import com.jarvis.core.common.model.IntentType
import com.jarvis.core.common.model.OnlineRequirement
import com.jarvis.core.common.model.ParameterType
import com.jarvis.core.common.model.RiskLevel
import com.jarvis.core.common.model.Slot
import com.jarvis.core.common.model.ToolCall
import com.jarvis.core.common.model.ToolDefinition
import com.jarvis.core.common.model.ToolParameter
import com.jarvis.core.common.model.ToolResult
import com.jarvis.core.common.model.ToolResultStatus
import com.jarvis.core.common.model.UserRequest
import com.jarvis.core.skills.SkillManifestRegistry
import com.jarvis.core.skills.SkillRetriever
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AssistantOrchestratorTest {

    @Test
    fun `custom name and wake address reach the same live command and dialogue routes`() {
        val seen = mutableListOf<String>()
        val registry = ToolRegistry().apply { register(FakeFlashlightTool()) }
        val engine = AssistantOrchestrator(
            brainRouter = object : BrainRouter {
                override fun route(request: UserRequest, history: List<String>, topSkills: List<BrainRouter.SkillInfo>): BrainResult {
                    seen += request.text
                    return TestRouter().route(request, history, topSkills)
                }
            },
            skillRetriever = SkillRetriever(SkillManifestRegistry()),
            toolRegistry = registry,
            toolExecutor = DefaultToolExecutor(registry),
            toolPolicy = RiskBasedPolicy(),
            context = ConversationContext(),
            longTermMemory = FakeMemory(),
            dialogue = DialogueResponder(null, assistantName = { "Алиса" }),
            fastSemantic = com.jarvis.core.runtime.semantic.SemanticInterpreter { null },
            stripAddress = { com.jarvis.core.nlp.AssistantIdentity.stripAddress(it, "Алиса", "Пятница") },
        )
        val action = engine.process(UserRequest("Пятница, включи фонарик"))
        assertEquals(ToolResultStatus.SUCCESS, action.toolResult?.status)
        assertTrue(seen.toString(), seen.contains("включи фонарик"))
        val reply = engine.process(UserRequest("Алиса, кто ты"))
        assertTrue(reply.replyText, reply.replyText.contains("Алиса"))
        assertTrue(seen.toString(), seen.contains("кто ты"))
    }

    private class FakeFlashlightTool(private val risk: RiskLevel = RiskLevel.SAFE) : Tool {
        override val definition = ToolDefinition(
            id = "flashlight",
            name = "Фонарик",
            description = "Тестовая реализация",
            parameters = listOf(
                ToolParameter("action", "on/off", ParameterType.ENUM, required = true, allowedValues = listOf("on", "off"))
            ),
            riskLevel = risk,
            onlineRequirement = OnlineRequirement.LOCAL_ONLY
        )

        override fun execute(call: ToolCall): ToolResult {
            val wantOn = call.arguments["action"] == "on"
            return ToolResult(
                requestId = call.requestId,
                toolId = definition.id,
                status = ToolResultStatus.SUCCESS,
                message = if (wantOn) "Фонарик включён." else "Фонарик выключен.",
                data = mapOf("on" to wantOn)
            )
        }
    }

    /** Роутер, который «кто ты» → Chat, остальное → фонарик. */
    private class TestRouter : BrainRouter {
        override fun route(
            request: UserRequest,
            history: List<String>,
            topSkills: List<BrainRouter.SkillInfo>
        ): BrainResult {
            val t = request.text.lowercase().trim()
            return if (t.contains("кто ты") || t.contains("привет") || t.contains("расскажи анекдот")) {
                BrainResult.Chat(confidence = 0.9f)
            } else {
                BrainResult.SkillCall(
                    intent = Intent(
                        type = IntentType.FLASHLIGHT,
                        normalizedText = request.text,
                        slots = mapOf("action" to Slot("action", "on")),
                        confidence = 0.95f,
                        confidenceLevel = ConfidenceLevel.HIGH
                    ),
                    confidence = 0.95f
                )
            }
        }
    }

    private fun orchestrator(tool: Tool): AssistantOrchestrator {
        val registry = ToolRegistry().apply { register(tool) }
        return AssistantOrchestrator(
            brainRouter = TestRouter(),
            skillRetriever = SkillRetriever(SkillManifestRegistry(), k = 6),
            toolRegistry = registry,
            toolExecutor = DefaultToolExecutor(registry),
            toolPolicy = RiskBasedPolicy(),
            context = ConversationContext(),
            longTermMemory = FakeMemory(),
            dialogue = FakeDialogue()
        )
    }

    private fun semanticCalls(online: Boolean, preferCloud: Boolean): Int {
        val calls = java.util.concurrent.atomic.AtomicInteger(0)
        val registry = ToolRegistry().apply { register(FakeFlashlightTool()) }
        AssistantOrchestrator(
            brainRouter = TestRouter(),
            skillRetriever = SkillRetriever(SkillManifestRegistry(), k = 6),
            toolRegistry = registry,
            toolExecutor = DefaultToolExecutor(registry),
            toolPolicy = RiskBasedPolicy(),
            context = ConversationContext(),
            longTermMemory = FakeMemory(),
            dialogue = FakeDialogue(),
            fastSemantic = com.jarvis.core.runtime.semantic.SemanticInterpreter { null },
            llmSemantic = com.jarvis.core.runtime.semantic.SemanticInterpreter { calls.incrementAndGet(); null },
            isOnlineForAi = { online },
            preferCloudForAi = { preferCloud },
        ).process(UserRequest("назови столицу канады"))
        return calls.get()
    }

    @Test
    fun `local semantic llm skipped when cloud is available`() {
        assertEquals(0, semanticCalls(online = true, preferCloud = true))
    }

    @Test
    fun `local semantic llm used when cloud is not an option`() {
        assertEquals(1, semanticCalls(online = false, preferCloud = true))
        assertEquals(1, semanticCalls(online = true, preferCloud = false))
    }

    private class FakeWeatherTool : Tool {
        override val definition = ToolDefinition(
            id = "weather", name = "Погода", description = "тест", parameters = emptyList(),
            riskLevel = RiskLevel.SAFE, onlineRequirement = OnlineRequirement.LOCAL_ONLY,
        )
        override fun execute(call: ToolCall) = ToolResult(
            requestId = call.requestId, toolId = "weather", status = ToolResultStatus.SUCCESS,
            message = "Завтра дождь.",
        )
    }

    /** Модель сначала вызывает инструмент, потом отвечает по его данным. */
    @Test
    fun `data tool result goes back to the model`() {
        val asked = mutableListOf<String>()
        val registry = ToolRegistry().apply { register(FakeWeatherTool()) }
        val r = AssistantOrchestrator(
            brainRouter = object : BrainRouter {
                override fun route(request: UserRequest, history: List<String>, topSkills: List<BrainRouter.SkillInfo>) =
                    BrainResult.Chat(confidence = 0.9f)
            },
            skillRetriever = SkillRetriever(SkillManifestRegistry(), k = 6),
            toolRegistry = registry, toolExecutor = DefaultToolExecutor(registry), toolPolicy = RiskBasedPolicy(),
            context = ConversationContext(), longTermMemory = FakeMemory(),
            dialogue = object : DialogueResponder(null) {
                override fun respondDetailed(
                    userText: String, history: List<String>, memories: String,
                    assembled: com.jarvis.core.llm.AssembledLlmContext?,
                ): DialogueResult {
                    asked += userText
                    val reply = if (asked.size == 1) "ACT {\"tool\":\"weather\",\"args\":{}}" else "Зонт пригодится, сэр."
                    return DialogueResult(reply, DialogueResult.Kind.LLM)
                }
            },
        ).process(UserRequest("нужен ли завтра зонт"))
        assertEquals("Зонт пригодится, сэр.", r.replyText)
        assertTrue(asked[1], asked[1].contains("Завтра дождь."))
    }

    private class RecordingTool(id: String, private val log: MutableList<String>) : Tool {
        override val definition = ToolDefinition(
            id = id, name = id, description = "тест", parameters = emptyList(),
            riskLevel = RiskLevel.SAFE, onlineRequirement = OnlineRequirement.LOCAL_ONLY,
        )
        override fun execute(call: ToolCall): ToolResult {
            log += definition.id
            return ToolResult(call.requestId, definition.id, ToolResultStatus.SUCCESS, "Ок.")
        }
    }

    @Test
    fun `ready routines and names run through tools before semantic cloud or native routing`() {
        val done = mutableListOf<String>()
        val aliases = mutableMapOf<String, com.jarvis.core.routines.ReadyRoutine>()
        var selectedApp: com.jarvis.core.routines.ReadyApp? = null
        val store = object : com.jarvis.core.routines.ReadyRoutineStore {
            override fun app(mode: com.jarvis.core.routines.ReadyMode) = selectedApp
            override fun setApp(mode: com.jarvis.core.routines.ReadyMode, app: com.jarvis.core.routines.ReadyApp): Boolean { selectedApp = app; return true }
            override fun aliases() = aliases.toMap()
            override fun saveAlias(name: String, routine: com.jarvis.core.routines.ReadyRoutine): Boolean { aliases[name] = routine; return true }
            override fun removeAlias(name: String) = aliases.remove(name) != null
        }
        val registry = ToolRegistry().apply {
            register(RecordingTool("timer", done))
            register(RecordingTool("launcher", done))
        }
        val orch = AssistantOrchestrator(
            brainRouter = object : BrainRouter {
                override fun route(request: UserRequest, history: List<String>, topSkills: List<BrainRouter.SkillInfo>): BrainResult = error("Ready routine reached brain router")
            },
            skillRetriever = SkillRetriever(SkillManifestRegistry()), toolRegistry = registry,
            toolExecutor = DefaultToolExecutor(registry), toolPolicy = RiskBasedPolicy(),
            context = ConversationContext(), longTermMemory = FakeMemory(), dialogue = FakeDialogue(),
            fastSemantic = com.jarvis.core.runtime.semantic.SemanticInterpreter { error("Ready routine reached semantic router") },
            readyRoutines = ReadyRoutineController(store, resolveApp = { com.jarvis.core.routines.ReadyApp("notes.app", "Конспекты") },
                available = { true }, home = { null }),
        )
        val question = orch.process(UserRequest("Джарвис, я собираюсь учиться. Давай на 40 минут"))
        assertEquals(com.jarvis.core.common.model.AssistantResponseStatus.NEEDS_CLARIFICATION, question.status)
        assertTrue(done.isEmpty())
        assertEquals(com.jarvis.core.common.model.AssistantResponseStatus.PROCESSED, orch.process(UserRequest("Конспекты")).status)
        assertEquals(listOf("timer", "launcher"), done)
        assertTrue(orch.process(UserRequest("Назови это сессия")).replyText.contains("Запомнил"))
        done.clear()
        orch.process(UserRequest("Джарвис, сессия"))
        assertEquals(listOf("timer", "launcher"), done)
    }

    @Test
    fun `translator mode translates until told to stop`() {
        val asked = mutableListOf<String>()
        val registry = ToolRegistry()
        val orch = AssistantOrchestrator(
            brainRouter = RuleBasedBrain(), skillRetriever = SkillRetriever(SkillManifestRegistry(), k = 6),
            toolRegistry = registry, toolExecutor = DefaultToolExecutor(registry), toolPolicy = RiskBasedPolicy(),
            context = ConversationContext(), longTermMemory = FakeMemory(),
            dialogue = object : DialogueResponder(null) {
                override fun respondDetailed(
                    userText: String, history: List<String>, memories: String,
                    assembled: com.jarvis.core.llm.AssembledLlmContext?,
                ): DialogueResult {
                    asked += userText
                    return DialogueResult("Good morning", DialogueResult.Kind.LLM)
                }
            },
        )
        try {
            assertTrue(orch.process(UserRequest("включи переводчик на английский")).replyText.contains("английский"))
            assertEquals("Good morning", orch.process(UserRequest("выключи фонарик")).replyText)
            assertTrue(asked.single(), asked.single().contains("выключи фонарик"))
            assertEquals("Переводчик выключен, сэр.", orch.process(UserRequest("стоп перевод")).replyText)
        } finally {
            com.jarvis.core.nlp.Translator.active = null
        }
    }

    @Test
    fun `routine runs its steps and answers once`() {
        val done = mutableListOf<String>()
        val registry = ToolRegistry().apply {
            listOf("music", "flashlight", "brightness", "system.setting").forEach { register(RecordingTool(it, done)) }
        }
        val r = AssistantOrchestrator(
            brainRouter = RuleBasedBrain(), skillRetriever = SkillRetriever(SkillManifestRegistry(), k = 6),
            toolRegistry = registry, toolExecutor = DefaultToolExecutor(registry), toolPolicy = RiskBasedPolicy(),
            context = ConversationContext(), longTermMemory = FakeMemory(), dialogue = FakeDialogue(),
        ).process(UserRequest("я ложусь спать"))
        assertEquals(listOf("music", "flashlight", "brightness", "system.setting"), done)
        assertEquals("Спокойной ночи, сэр.", r.replyText)
    }

    @Test
    fun `executed action gets the style but plain answers do not`() {
        val registry = ToolRegistry().apply { register(FakeFlashlightTool()) }
        val orch = AssistantOrchestrator(
            brainRouter = TestRouter(), skillRetriever = SkillRetriever(SkillManifestRegistry(), k = 6),
            toolRegistry = registry, toolExecutor = DefaultToolExecutor(registry), toolPolicy = RiskBasedPolicy(),
            context = ConversationContext(), longTermMemory = FakeMemory(), dialogue = FakeDialogue(),
            confirmationStyle = { "$it!" },
        )
        assertEquals("Фонарик включён.!", orch.process(UserRequest("включи фонарик")).replyText)
        assertEquals("hello-from-fake", orch.process(UserRequest("кто ты")).replyText)
    }

    private fun modelReplies(reply: String, tool: Tool): com.jarvis.core.common.model.AssistantResponse {
        val registry = ToolRegistry().apply { register(tool) }
        return AssistantOrchestrator(
            brainRouter = object : BrainRouter {
                override fun route(
                    request: UserRequest,
                    history: List<String>,
                    topSkills: List<BrainRouter.SkillInfo>,
                ): BrainResult = BrainResult.Chat(confidence = 0.9f)
            },
            skillRetriever = SkillRetriever(SkillManifestRegistry(), k = 6),
            toolRegistry = registry,
            toolExecutor = DefaultToolExecutor(registry),
            toolPolicy = RiskBasedPolicy(),
            context = ConversationContext(),
            longTermMemory = FakeMemory(),
            dialogue = object : DialogueResponder(null) {
                override fun respondDetailed(
                    userText: String,
                    history: List<String>,
                    memories: String,
                    assembled: com.jarvis.core.llm.AssembledLlmContext?,
                ) = DialogueResult(reply, DialogueResult.Kind.LLM)
            },
        ).process(UserRequest("хочу побольше света"))
    }

    @Test
    fun `model tool action executes tool`() {
        val r = modelReplies("""ACT {"tool":"flashlight","args":{"action":"on"}}""", FakeFlashlightTool())
        assertEquals("Фонарик включён.", r.replyText)
        assertEquals(com.jarvis.core.common.model.ToolResultStatus.SUCCESS, r.toolResult?.status)
    }

    /** Модель не может обойти подтверждение: опасный инструмент спросит, как и для правил. */
    @Test
    fun `model tool action still needs confirmation`() {
        val r = modelReplies(
            """ACT {"tool":"flashlight","args":{"action":"on"}}""",
            FakeFlashlightTool(RiskLevel.CONFIRM),
        )
        assertEquals(com.jarvis.core.common.model.AssistantResponseStatus.NEEDS_CONFIRMATION, r.status)
    }

    /** Испорченный вызов нельзя озвучить как текст. */
    @Test
    fun `broken model action is not spoken`() {
        val r = modelReplies("""ACT {"tool":"flash""", FakeFlashlightTool())
        assertEquals(com.jarvis.core.common.model.AssistantResponseStatus.FAILED, r.status)
        assertTrue(r.replyText, !r.replyText.contains("ACT"))
    }

    @Test
    fun `known flashlight request produces PROCESSED response`() {
        val response = orchestrator(FakeFlashlightTool()).process(UserRequest("включи фонарик"))

        assertEquals(com.jarvis.core.common.model.AssistantResponseStatus.PROCESSED, response.status)
        assertEquals("Фонарик включён.", response.replyText)
        assertEquals(com.jarvis.core.common.model.ToolResultStatus.SUCCESS, response.toolResult?.status)
        assertEquals("FAST_SKILL", response.route)
        assertNotNull(response.verification)
    }

    @Test
    fun `chat routing goes to dialogue responder`() {
        val orch = orchestrator(FakeFlashlightTool())
        val response = orch.process(UserRequest("кто ты"))

        assertEquals(com.jarvis.core.common.model.AssistantResponseStatus.PROCESSED, response.status)
        assertEquals("hello-from-fake", response.replyText)
        assertEquals("TEMPLATE", response.route)
        assertEquals(response.requestId, orch.lastTrace?.requestId)
    }

    @Test
    fun `blocked tool is denied by policy`() {
        val response = orchestrator(FakeFlashlightTool(RiskLevel.BLOCKED)).process(UserRequest("включи фонарик"))

        assertEquals(com.jarvis.core.common.model.AssistantResponseStatus.DENIED, response.status)
    }

    @Test
    fun `confirm-risk tool requests confirmation`() {
        val response = orchestrator(FakeFlashlightTool(RiskLevel.CONFIRM)).process(UserRequest("включи фонарик"))

        assertEquals(com.jarvis.core.common.model.AssistantResponseStatus.NEEDS_CONFIRMATION, response.status)
        assertTrue(response.replyText.contains("да", ignoreCase = true))
    }

    @Test
    fun `confirm-risk tool executes after yes`() {
        val context = ConversationContext()
        val registry = ToolRegistry().apply { register(FakeFlashlightTool(RiskLevel.CONFIRM)) }
        val brain = AssistantOrchestrator(
            brainRouter = TestRouter(),
            skillRetriever = SkillRetriever(SkillManifestRegistry(), k = 6),
            toolRegistry = registry,
            toolExecutor = DefaultToolExecutor(registry),
            toolPolicy = RiskBasedPolicy(),
            context = context,
            longTermMemory = FakeMemory(),
            dialogue = FakeDialogue(),
        )
        val ask = brain.process(UserRequest("включи фонарик"))
        assertEquals(com.jarvis.core.common.model.AssistantResponseStatus.NEEDS_CONFIRMATION, ask.status)
        val done = brain.process(UserRequest("да"))
        assertEquals(com.jarvis.core.common.model.AssistantResponseStatus.PROCESSED, done.status)
    }

    @Test
    fun `message reply waits for confirmation and no cancels it`() {
        var sent = 0
        val tool = object : com.jarvis.core.common.Tool {
            override val definition = com.jarvis.core.common.model.ToolDefinition(
                id = "notifications.reply", name = "Ответ", description = "ответ",
                parameters = emptyList(), riskLevel = RiskLevel.CONFIRM,
                onlineRequirement = com.jarvis.core.common.model.OnlineRequirement.LOCAL_ONLY,
            )
            override fun execute(call: com.jarvis.core.common.model.ToolCall): com.jarvis.core.common.model.ToolResult {
                sent++
                return com.jarvis.core.common.model.ToolResult(
                    call.requestId, definition.id, com.jarvis.core.common.model.ToolResultStatus.SUCCESS, "ok",
                )
            }
        }
        fun brain(): AssistantOrchestrator {
            val registry = ToolRegistry().apply { register(tool) }
            return AssistantOrchestrator(
                brainRouter = RuleBasedBrain(),
                skillRetriever = SkillRetriever(SkillManifestRegistry(), k = 6),
                toolRegistry = registry,
                toolExecutor = DefaultToolExecutor(registry),
                toolPolicy = RiskBasedPolicy(),
                context = ConversationContext(),
                longTermMemory = FakeMemory(),
                dialogue = FakeDialogue(),
            )
        }
        val refused = brain()
        val ask = refused.process(UserRequest("ответь что понял"))
        assertEquals(com.jarvis.core.common.model.AssistantResponseStatus.NEEDS_CONFIRMATION, ask.status)
        assertTrue(ask.replyText, ask.replyText.contains("«понял»"))
        refused.process(UserRequest("нет"))
        assertEquals(0, sent)

        val accepted = brain()
        accepted.process(UserRequest("ответь что понял"))
        accepted.process(UserRequest("да"))
        assertEquals(1, sent)
    }

    @Test
    fun `assistant reply is added to conversation context`() {
        val context = ConversationContext()
        val registry = ToolRegistry().apply { register(FakeFlashlightTool()) }
        val brain = AssistantOrchestrator(
            brainRouter = TestRouter(),
            skillRetriever = SkillRetriever(SkillManifestRegistry(), k = 6),
            toolRegistry = registry,
            toolExecutor = DefaultToolExecutor(registry),
            toolPolicy = RiskBasedPolicy(),
            context = context,
            longTermMemory = FakeMemory(),
            dialogue = FakeDialogue()
        )

        brain.process(UserRequest("выключи фонарик"))

        assertEquals(
            listOf("user: выключи фонарик", "assistant: Фонарик включён."),
            context.messages
        )
    }

    @Test
    fun `replay last tool after ещё раз`() {
        val context = ConversationContext()
        val registry = ToolRegistry().apply { register(FakeFlashlightTool()) }
        val brain = AssistantOrchestrator(
            brainRouter = TestRouter(),
            skillRetriever = SkillRetriever(SkillManifestRegistry(), k = 6),
            toolRegistry = registry,
            toolExecutor = DefaultToolExecutor(registry),
            toolPolicy = RiskBasedPolicy(),
            context = context,
            longTermMemory = FakeMemory(),
            dialogue = FakeDialogue(),
        )
        val first = brain.process(UserRequest("включи фонарик"))
        assertEquals(com.jarvis.core.common.model.AssistantResponseStatus.PROCESSED, first.status)
        assertNotNull(context.lastToolCall)

        val again = brain.process(UserRequest("ещё раз"))
        assertEquals(com.jarvis.core.common.model.AssistantResponseStatus.PROCESSED, again.status)
        assertEquals("Фонарик включён.", again.replyText)
        assertEquals("flashlight", again.toolResult?.toolId)
    }

    @Test
    fun `personal commands execute before semantic and stay out of cloud history`() {
        val context = ConversationContext()
        val registry = ToolRegistry().apply { register(FakeFlashlightTool()) }
        var observed = 0
        val brain = AssistantOrchestrator(
            brainRouter = object : BrainRouter {
                override fun route(request: UserRequest, history: List<String>, topSkills: List<BrainRouter.SkillInfo>): BrainResult = error("personal command reached router")
            },
            skillRetriever = SkillRetriever(SkillManifestRegistry()), toolRegistry = registry,
            toolExecutor = DefaultToolExecutor(registry), toolPolicy = RiskBasedPolicy(),
            context = context, longTermMemory = FakeMemory(), dialogue = FakeDialogue(),
            fastSemantic = com.jarvis.core.runtime.semantic.SemanticInterpreter { error("personal command reached semantic interpreter") },
            personalAccepts = { true },
            personalCommands = { request, execute -> execute(ToolCall(requestId = request.requestId, toolId = "flashlight", arguments = mapOf("action" to "on"))) },
            onToolCompleted = { _, _, _ -> observed++ },
        )
        val response = brain.process(UserRequest("мой личный навык"))
        assertEquals(com.jarvis.core.common.model.AssistantResponseStatus.PROCESSED, response.status)
        assertTrue(context.messages.isEmpty())
        assertEquals(null, context.lastToolCall)
        assertEquals(0, observed)
        assertEquals("[личная команда]", brain.lastTrace?.inputPreview)
    }

    @Test
    fun `normal successful tool reports its real result to learning once`() {
        val registry = ToolRegistry().apply { register(FakeFlashlightTool()) }
        val seen = mutableListOf<ToolResult>()
        val brain = AssistantOrchestrator(
            brainRouter = TestRouter(), skillRetriever = SkillRetriever(SkillManifestRegistry()),
            toolRegistry = registry, toolExecutor = DefaultToolExecutor(registry), toolPolicy = RiskBasedPolicy(),
            context = ConversationContext(), longTermMemory = FakeMemory(), dialogue = FakeDialogue(),
            onToolCompleted = { _, _, result -> seen += result },
        )
        brain.process(UserRequest("включи фонарик"))
        assertEquals(1, seen.size)
        assertEquals(ToolResultStatus.SUCCESS, seen.single().status)
        assertEquals(true, seen.single().data["on"])
    }

    @Test
    fun `pending safety confirmation has priority over a learning yes`() {
        val registry = ToolRegistry().apply { register(FakeFlashlightTool(RiskLevel.CONFIRM)) }
        val brain = AssistantOrchestrator(
            brainRouter = TestRouter(), skillRetriever = SkillRetriever(SkillManifestRegistry()),
            toolRegistry = registry, toolExecutor = DefaultToolExecutor(registry), toolPolicy = RiskBasedPolicy(),
            context = ConversationContext(), longTermMemory = FakeMemory(), dialogue = FakeDialogue(),
            personalAccepts = { it.text == "да" },
            personalCommands = { request, _ -> if (request.text == "да") error("learning stole a safety confirmation") else null },
        )
        assertEquals(com.jarvis.core.common.model.AssistantResponseStatus.NEEDS_CONFIRMATION, brain.process(UserRequest("включи фонарик")).status)
        assertEquals(com.jarvis.core.common.model.AssistantResponseStatus.PROCESSED, brain.process(UserRequest("да")).status)
    }

    /** Фейковый диалог без Context. */
    private class FakeDialogue : DialogueResponder(null) {
        override fun respond(userText: String, history: List<String>, memories: String): String =
            "hello-from-fake"

        override fun respondDetailed(
            userText: String,
            history: List<String>,
            memories: String,
            assembled: com.jarvis.core.llm.AssembledLlmContext?,
        ): DialogueResult = DialogueResult(
            text = "hello-from-fake",
            kind = DialogueResult.Kind.TEMPLATE,
            reason = "fake",
        )
    }

    /** Фейковая LongTermMemory без SQLite (юнит-тесты не имеют Context). */
    private class FakeMemory : LongTermMemoryInterface {
        private val facts = mutableListOf<LongTermMemory.MemoryFact>()
        override fun retrieve(query: String, limit: Int): List<LongTermMemory.MemoryFact> = emptyList()
        override fun add(text: String, category: String, source: String): Boolean {
            facts += LongTermMemory.MemoryFact(
                id = facts.size.toLong() + 1,
                text = text,
                category = category,
                createdAt = System.currentTimeMillis(),
                source = source
            )
            return true
        }
        override fun all(): List<LongTermMemory.MemoryFact> = facts.toList()
        override fun remove(id: Long): Boolean = facts.removeAll { it.id == id }
        override fun clear() = facts.clear()
        override fun count(): Int = facts.size
    }
    @Test fun explicitAgentReceivesUnchangedTaskInsteadOfSemanticRewrite() {
        var captured: Any? = null
        val tool = object : Tool {
            override val definition = ToolDefinition(
                id = "agent.run", name = "Агент", description = "Тест",
                parameters = listOf(ToolParameter("goal", "Задача", ParameterType.STRING, required = true)),
                riskLevel = RiskLevel.SAFE, onlineRequirement = OnlineRequirement.ONLINE_ALLOWED,
            )

            override fun execute(call: ToolCall): ToolResult {
                captured = call.arguments["goal"]
                return ToolResult(call.requestId, definition.id, ToolResultStatus.SUCCESS, "Приступаю.")
            }
        }
        val goal = "открой Избранное и введи «Тест: A-12», но не отправляй"
        orchestrator(tool).process(UserRequest("Сделай сам: $goal"))
        assertEquals(goal, captured)
    }
}
