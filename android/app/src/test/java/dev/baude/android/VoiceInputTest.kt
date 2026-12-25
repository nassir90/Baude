package dev.baude.android

import android.Manifest
import android.app.Application
import android.os.Bundle
import android.os.Looper
import android.speech.SpeechRecognizer
import androidx.test.core.app.ApplicationProvider
import org.junit.After
import org.junit.Assert.*
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowSpeechRecognizer
import java.time.Duration

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class VoiceInputTest {
    private val app get() = ApplicationProvider.getApplicationContext<Application>()
    private val sent = mutableListOf<Pair<String, Boolean>>()

    @Before fun setup() {
        Mesh.app = app
        shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
        ShadowSpeechRecognizer.setIsOnDeviceRecognitionAvailable(true)
    }

    @After fun close() = Dictating.cancel()

    private fun input(name: String, follows: Boolean = true): VoiceInput {
        var draft = name
        return VoiceInput(app, Chat("test", name), name, follows, { draft }, { draft = it },
            { now -> sent.add(draft to now) })
    }

    private fun words(value: String) = Bundle().apply {
        putStringArrayList(SpeechRecognizer.RESULTS_RECOGNITION, arrayListOf(value))
    }

    private fun advance(ms: Long = 12000) = shadowOf(Looper.getMainLooper()).idleFor(Duration.ofMillis(ms))

    @Test fun changingChatsKeepsDraftAndRejectsLateWords() {
        val first = input("first")
        val second = input("second")
        val old = Dictation(first)
        old.start()
        old.onResults(words("draft."))
        Dictating.leave(first)
        assertNull(Dictating.now)
        assertEquals(Dictating.Mode.Recording, Dictating.pending)
        Dictating.enter(second)
        old.onResults(words("too late"))
        advance()
        assertTrue(sent.isEmpty())
        assertNull(first.active)
        assertFalse(second.active!!.paused)
        second.active!!.onPartialResults(words("new speech"))
        assertEquals("first draft.", first.text())
        assertEquals("second new speech", second.text())
    }

    @Test fun scopedEditorsDoNotInheritOrTransferSpeech() {
        val chat = input("chat")
        val feedback = input("feedback", false)
        Dictation(chat).start()
        Dictating.leave(chat)
        Dictating.enter(feedback)
        assertNull(Dictating.now)
        assertNull(Dictating.pending)
        Dictation(feedback).start()
        feedback.active!!.onPartialResults(words("one"))
        Dictating.leave(feedback)
        Dictating.enter(chat)
        assertNull(Dictating.now)
        assertEquals("feedback one", feedback.text())
        assertEquals("chat", chat.text())
    }

    @Test fun dictationNeverSendsAfterSilenceAndPauseSurvivesAHandoff() {
        val input = input("notes")
        Dictation(input).start()
        val first = input.active!!
        first.onResults(words("a sentence."))
        advance()
        assertTrue(sent.isEmpty())
        first.onResults(words("another."))
        first.togglePause()
        assertTrue(input.active!!.paused)
        first.onPartialResults(words("stale"))
        advance()
        assertTrue(sent.isEmpty())
        val other = this.input("other")
        Dictating.leave(input)
        Dictating.enter(other)
        assertTrue(other.active!!.paused)
        other.active!!.togglePause()
        assertFalse(other.active!!.paused)
        assertEquals("other", other.text())
        assertEquals("notes a sentence. another.", input.text())
    }

    @Test fun finalPhraseWinsOnceAndKeepsTyping() {
        val input = input("before")
        val listener = Dictation(input)
        listener.start()
        input.write("typed before first callback")
        listener.onPartialResults(words("hel"))
        input.write(input.text() + "!")
        listener.submit(true)
        listener.submit(false)
        listener.onResults(words("hello"))
        listener.onResults(words("duplicate"))
        advance()
        assertEquals(listOf("typed before first callback hello!" to true), sent)
        assertNull(Dictating.now)
    }

    @Test fun editedDraftAndSlashCommandsAreNeverSentByTimer() {
        val input = input("notes")
        val d = Dictation(input)
        d.start()
        d.onResults(words("done."))
        input.write("/help")
        advance()
        d.onResults(words("please."))
        advance()
        assertTrue(sent.isEmpty())
        assertSame(d, input.active)
    }

    @Test fun timeoutSendsOnlyOnceAndCancelSendsNothing() {
        val input = input("hello")
        val first = Dictation(input)
        first.start()
        first.submit()
        first.cancel()
        advance()
        assertTrue(sent.isEmpty())
        val second = Dictation(input)
        second.start()
        second.submit()
        advance()
        second.onResults(words("late"))
        assertEquals(listOf("hello" to false), sent)
    }

    @Test fun stoppingKeepsTheLastWordsAndCanStillBeSent() {
        val input = input("notes")
        val d = Dictation(input)
        d.start()
        assertFalse(d.receiving)
        d.onReadyForSpeech(null)
        assertTrue(d.receiving)
        d.onResults(words("first."))
        assertTrue("on from one phrase to the next", d.receiving)
        d.stop()
        assertFalse(d.receiving)
        assertFalse(d.listening)
        assertFalse(d.sending)
        d.onPartialResults(words("last"))
        d.submit()
        assertTrue(d.sending)
        d.onResults(words("last words."))
        advance()
        assertEquals(listOf("notes first. last words." to false), sent)
        assertNull(Dictating.now)
        Dictation(input).start()
        input.active!!.stop()
        advance()
        assertNull(Dictating.now)
        assertEquals("stopping sends nothing", 1, sent.size)
    }

    @Test fun leavingAsItStopsOrSendsNeverTurnsTheMicrophoneOnInTheNextChat() {
        val first = input("first")
        Dictation(first).start()
        first.active!!.stop()
        assertNotNull("its last words still to come", first.active)
        Dictating.leave(first)
        assertNull(Dictating.pending)
        val second = input("second")
        Dictating.enter(second)
        assertNull(Dictating.now)
        assertTrue(sent.isEmpty())
        Dictation(second).start()
        second.active!!.onPartialResults(words("words"))
        second.active!!.submit()
        Dictating.leave(second)
        assertEquals("sent, though its chat was left at once", listOf("second words" to false), sent)
        val third = input("third")
        Dictating.enter(third)
        assertNull(Dictating.now)
        advance()
        assertEquals(1, sent.size)
    }

    @Test fun aBoxChangedAfterStoppingKeepsWhatTheUserMadeOfIt() {
        val input = input("")
        Dictation(input).start()
        val d = input.active!!
        d.onPartialResults(words("water the"))
        d.stop()
        d.onPartialResults(words("water the beds"))
        assertEquals("water the beds", input.text())
        input.write("")
        d.onResults(words("water the beds daily"))
        assertEquals("", input.text())
        assertNull(Dictating.now)
        assertTrue("a second tap there isn't a call", Dictating.justOver())
        advance()
        assertFalse(Dictating.justOver())
    }

    @Test fun physicalShiftSpaceOnlyJumpsOnAHold() {
        val chat = input("text")
        fun key(action: Int, elapsed: Long) = chat.sendShortcut(android.view.KeyEvent(
            1, elapsed + 1, action, android.view.KeyEvent.KEYCODE_SPACE, 0, android.view.KeyEvent.META_SHIFT_ON))
        assertFalse(key(android.view.KeyEvent.ACTION_DOWN, 0))
        val d = Dictation(chat)
        d.start()
        assertTrue(key(android.view.KeyEvent.ACTION_DOWN, 0))
        assertTrue(key(android.view.KeyEvent.ACTION_UP, 90))
        assertTrue(sent.isEmpty())
        assertSame(d, chat.active)
        assertTrue(key(android.view.KeyEvent.ACTION_DOWN, 0))
        assertTrue(key(android.view.KeyEvent.ACTION_UP, Tokens.Dictation.Hold.sendMs.toLong()))
        advance()
        assertEquals(listOf("text" to true), sent)
    }

    @Test fun notificationStopsOnlyItsOwnRecordingAndNeverShowsDraftText() {
        val service = org.robolectric.Robolectric.buildService(VoiceService::class.java).create().get()
        fun stopAction(): android.content.Intent {
            val request = checkNotNull(shadowOf(app).nextStartedService)
            service.onStartCommand(request, 0, 1)
            val note = checkNotNull(shadowOf(service).lastForegroundNotification)
            assertFalse(note.extras.toString().contains("private phrase"))
            return shadowOf(note.actions.single().actionIntent).savedIntent
        }
        val first = input("first")
        Dictation(first).start()
        first.active!!.onPartialResults(words("private phrase"))
        val stale = stopAction()
        val second = input("second")
        Dictating.enter(second)
        val current = stopAction()
        service.onStartCommand(stale, 0, 2)
        assertNotNull(second.active)
        service.onStartCommand(current, 0, 3)
        assertNull(Dictating.now)
        assertTrue(sent.isEmpty())
        assertEquals("first private phrase", first.text())
    }

    @Test fun callsWaitForSilenceAndQueueEachTurnOnce() {
        val chat = Chat("offline", "call")
        val call = VoiceCall(app, chat, chat.hostId)
        call.said("First phrase.")
        advance(3000)
        call.speechStarted()
        advance()
        assertTrue(chat.queued.isEmpty())
        call.said("Second phrase.")
        advance(2000)
        assertTrue(chat.queued.isEmpty())
        advance()
        assertEquals(listOf("First phrase. Second phrase."), chat.queued.map { it.text })
        call.said("Next turn.")
        advance()
        assertEquals(listOf("First phrase. Second phrase.", "Next turn."), chat.queued.map { it.text })
    }

    @Test fun cancelCallDropsOnlyTheUnsentTurnAndIgnoresLateRecognition() {
        val chat = Chat("offline", "call")
        val call = VoiceCall(app, chat, chat.hostId)
        call.said("Sent.")
        advance()
        call.said("Still talking.")
        call.stop()
        call.said("Late.")
        advance()
        assertEquals(listOf("Sent."), chat.queued.map { it.text })
        assertEquals("", call.pending)
    }
}
