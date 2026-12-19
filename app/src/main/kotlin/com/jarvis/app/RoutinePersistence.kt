package com.jarvis.app

import android.content.Context
import com.jarvis.core.planner.ActionPlan
import com.jarvis.core.planner.ActionPlanStatus
import com.jarvis.core.planner.PlanConditionOp
import com.jarvis.core.planner.PlanParameterBinding
import com.jarvis.core.planner.PlanRetryPolicy
import com.jarvis.core.planner.PlanStep
import com.jarvis.core.planner.PlanStepCondition
import com.jarvis.core.planner.PlanStepKind
import com.jarvis.core.routines.RoutineStatus
import com.jarvis.core.routines.SavedRoutine
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

object RoutinePersistence {
    private const val PREFS = "jarvis_prefs"
    private const val KEY = "items"
    private const val SEEDED = "seeded"
    private const val VERSION = 2
    private const val VERSION_KEY = "v"

    fun load(context: Context): List<SavedRoutine> {
        val raw = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            .getString(KEY, null) ?: return emptyList()
        return runCatching {
            val arr = JSONArray(raw)
            buildList {
                for (i in 0 until arr.length()) {
                    val o = arr.optJSONObject(i) ?: continue
                    val routine = decode(o) ?: continue
                    if (routine.status != RoutineStatus.SAVED &&
                        routine.status != RoutineStatus.DISABLED
                    ) {
                        continue
                    }
                    add(routine)
                }
            }
        }.getOrDefault(emptyList())
    }

    fun save(context: Context, routines: List<SavedRoutine>) {
        val arr = JSONArray()
        routines.forEach { arr.put(encode(it)) }
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            .edit().putString(KEY, arr.toString()).putBoolean(SEEDED, true).apply()
    }

    fun seeded(context: Context): Boolean =
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).getBoolean(SEEDED, false)

    fun markSeeded(context: Context) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            .edit().putBoolean(SEEDED, true).apply()
    }

    fun stub(id: String, title: String, nl: String, status: RoutineStatus): SavedRoutine =
        SavedRoutine(
            id = id,
            title = title.take(120).ifBlank { "Протокол" },
            naturalLanguage = nl.take(2000),
            plan = ActionPlan(
                planId = "plan-$id",
                goalId = "goal-$id",
                status = ActionPlanStatus.READY,
                steps = emptyList(),
                notes = listOf("persisted"),
            ),
            status = status,
            createdAtMillis = System.currentTimeMillis(),
        )

    /**
     * Декодирует запись. Старый формат (без "plan") превращается в stub,
     * но с сохранением исходного статуса и даты создания, если они были.
     */
    private fun decode(o: JSONObject): SavedRoutine? {
        val id = o.stringOrNull("id") ?: return null
        val title = o.stringOrNull("title") ?: return null
        val nl = o.optString("nl")
        val status = runCatching { RoutineStatus.valueOf(o.optString("status")) }
            .getOrDefault(RoutineStatus.SAVED)
        val planJson = if (o.optInt(VERSION_KEY, 1) >= 2) o.optJSONObject("plan") else null
        val plan = planJson?.let { p -> runCatching { decodePlan(p) }.getOrNull() }
            ?: return decodeLegacy(id, title, nl, status, o)
        return runCatching {
            SavedRoutine(
                id = id,
                title = title.take(120).ifBlank { "Протокол" },
                naturalLanguage = nl.take(2_000),
                plan = plan,
                status = status,
                createdAtMillis = o.optLong("createdAt", System.currentTimeMillis()),
                approvedAtMillis = if (o.has("approvedAt")) o.optLong("approvedAt") else null,
                sourceBehaviorKey = o.stringOrNull("sourceBehaviorKey"),
                notes = o.stringList("notes"),
            )
        }.getOrNull()
    }

    private fun decodeLegacy(
        id: String,
        title: String,
        nl: String,
        status: RoutineStatus,
        o: JSONObject,
    ): SavedRoutine = SavedRoutine(
        id = id,
        title = title.take(120).ifBlank { "Протокол" },
        naturalLanguage = nl.take(2_000),
        plan = ActionPlan(
            planId = "plan-$id",
            goalId = "goal-$id",
            status = ActionPlanStatus.READY,
            steps = emptyList(),
            notes = listOf("persisted"),
        ),
        status = status,
        createdAtMillis = o.optLong("createdAt", System.currentTimeMillis()),
        notes = o.stringList("notes"),
    )

    private fun encode(r: SavedRoutine): JSONObject = JSONObject()
        .put(VERSION_KEY, VERSION)
        .put("id", r.id)
        .put("title", r.title)
        .put("nl", r.naturalLanguage)
        .put("status", r.status.name)
        .put("createdAt", r.createdAtMillis)
        .putOpt("approvedAt", r.approvedAtMillis)
        .putOpt("sourceBehaviorKey", r.sourceBehaviorKey)
        .put("notes", JSONArray(r.notes))
        .put("plan", encodePlan(r.plan))

    private fun encodePlan(plan: ActionPlan): JSONObject {
        val resultSlots = JSONObject()
        plan.resultSlots.forEach { (k, v) -> resultSlots.put(k, v) }
        val steps = JSONArray()
        plan.steps.forEach { steps.put(encodeStep(it)) }
        return JSONObject()
            .put("planId", plan.planId)
            .put("goalId", plan.goalId)
            .put("status", plan.status.name)
            .put("steps", steps)
            .putOpt("entryStepId", plan.entryStepId)
            .put("cancellationRequested", plan.cancellationRequested)
            .put("resultSlots", resultSlots)
            .put("notes", JSONArray(plan.notes))
    }

    private fun encodeStep(step: PlanStep): JSONObject {
        val params = JSONObject()
        step.parameters.forEach { (k, v) -> params.put(k, v) }
        val binds = JSONArray()
        step.parameterBindings.forEach {
            binds.put(
                JSONObject()
                    .put("name", it.name)
                    .put("fromStepId", it.fromStepId)
                    .put("fromKey", it.fromKey),
            )
        }
        val condition = JSONObject()
            .put("op", step.condition.op.name)
            .putOpt("dependsOnStepId", step.condition.dependsOnStepId)
            .putOpt("resultKey", step.condition.resultKey)
            .putOpt("expectedValue", step.condition.expectedValue)
        return JSONObject()
            .put("stepId", step.stepId)
            .put("kind", step.kind.name)
            .putOpt("toolId", step.toolId)
            .putOpt("capabilityId", step.capabilityId)
            .put("parameters", params)
            .put("parameterBindings", binds)
            .put("dependsOn", JSONArray(step.dependsOn))
            .put("condition", condition)
            .put("requiresConfirmation", step.requiresConfirmation)
            .put("retry", JSONObject()
                .put("maxAttempts", step.retry.maxAttempts)
                .put("onlyIfRetryable", step.retry.onlyIfRetryable))
            .put("waitMs", step.waitMs)
            .putOpt("branchOnSuccess", step.branchOnSuccess)
            .putOpt("branchOnFailure", step.branchOnFailure)
            .put("cancelOnFailure", step.cancelOnFailure)
            .put("displaySummary", step.displaySummary)
            .put("notes", JSONArray(step.notes))
    }

    private fun decodePlan(o: JSONObject): ActionPlan {
        val stepsJson = o.optJSONArray("steps") ?: JSONArray()
        val steps = buildList {
            for (i in 0 until stepsJson.length()) {
                val s = stepsJson.optJSONObject(i) ?: continue
                add(decodeStep(s))
            }
        }
        val slots = mutableMapOf<String, String>()
        o.optJSONObject("resultSlots")?.let { rs ->
            rs.keys().forEach { k -> slots[k] = rs.optString(k) }
        }
        val status = runCatching { ActionPlanStatus.valueOf(o.optString("status")) }
            .getOrDefault(ActionPlanStatus.READY)
        val cancellation =
            o.optBoolean("cancellationRequested", false) || status == ActionPlanStatus.CANCELLED
        return ActionPlan(
            planId = o.optString("planId").ifBlank { "plan-restored" },
            goalId = o.optString("goalId").ifBlank { "goal-restored" },
            status = if (cancellation) ActionPlanStatus.CANCELLED else status,
            steps = steps,
            entryStepId = o.stringOrNull("entryStepId") ?: steps.firstOrNull()?.stepId,
            cancellationRequested = cancellation,
            resultSlots = slots,
            notes = o.stringList("notes"),
        )
    }

    private fun decodeStep(o: JSONObject): PlanStep {
        val kind = runCatching { PlanStepKind.valueOf(o.optString("kind")) }
            .getOrDefault(PlanStepKind.NOOP)
        val params = linkedMapOf<String, String>()
        o.optJSONObject("parameters")?.let { p ->
            p.keys().forEach { k -> params[k] = p.optString(k) }
        }
        val binds = mutableListOf<PlanParameterBinding>()
        o.optJSONArray("parameterBindings")?.let { arr ->
            for (i in 0 until arr.length()) {
                val b = arr.optJSONObject(i) ?: continue
                runCatching {
                    binds += PlanParameterBinding(
                        name = b.optString("name"),
                        fromStepId = b.optString("fromStepId"),
                        fromKey = b.stringOrNull("fromKey") ?: "output",
                    )
                }
            }
        }
        val conditionJson = o.optJSONObject("condition") ?: JSONObject()
        val condition = runCatching {
            PlanStepCondition(
                op = runCatching { PlanConditionOp.valueOf(conditionJson.optString("op")) }
                    .getOrDefault(PlanConditionOp.ALWAYS),
                dependsOnStepId = conditionJson.stringOrNull("dependsOnStepId"),
                resultKey = conditionJson.stringOrNull("resultKey"),
                expectedValue = conditionJson.stringOrNull("expectedValue"),
            )
        }.getOrDefault(PlanStepCondition())
        val retryJson = o.optJSONObject("retry") ?: JSONObject()
        val retry = runCatching {
            PlanRetryPolicy(
                maxAttempts = retryJson.optInt("maxAttempts", 1).coerceIn(1, PlanRetryPolicy.MAX_ATTEMPTS),
                onlyIfRetryable = retryJson.optBoolean("onlyIfRetryable", true),
            )
        }.getOrDefault(PlanRetryPolicy())
        return PlanStep(
            stepId = o.optString("stepId").ifBlank { "step-restored" },
            kind = kind,
            toolId = o.stringOrNull("toolId"),
            capabilityId = o.stringOrNull("capabilityId"),
            parameters = params,
            parameterBindings = binds,
            dependsOn = o.stringList("dependsOn"),
            condition = condition,
            requiresConfirmation = o.optBoolean("requiresConfirmation", false),
            retry = retry,
            waitMs = o.optLong("waitMs", 0L).coerceIn(0L, PlanStep.MAX_WAIT_MS),
            branchOnSuccess = o.stringOrNull("branchOnSuccess"),
            branchOnFailure = o.stringOrNull("branchOnFailure"),
            cancelOnFailure = o.optBoolean("cancelOnFailure", false),
            displaySummary = o.optString("displaySummary"),
            notes = o.stringList("notes"),
        )
    }

    private fun JSONObject.stringOrNull(key: String): String? {
        if (!has(key) || isNull(key)) return null
        return optString(key).takeIf { it.isNotEmpty() }
    }

    private fun JSONObject.stringList(key: String): List<String> {
        val arr = optJSONArray(key) ?: return emptyList()
        return buildList {
            for (i in 0 until arr.length()) {
                val v = arr.optString(i)
                if (v.isNotEmpty()) add(v)
            }
        }
    }
}
