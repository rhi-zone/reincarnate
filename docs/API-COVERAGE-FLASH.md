# Flash (ActionScript 3.0) API Coverage

Tracks implementation status of AS3 APIs relevant to Flash game/app decompilation.
Only flash.\* packages and top-level builtins are tracked — AIR, Flex (mx.\*),
and LiveCycle (com.adobe.\*) packages are out of scope.

References:
- [AS3 API Reference (AIRSDK)](https://airsdk.dev/reference/actionscript/3.0/)
- [AS3 API Reference (Adobe)](https://help.adobe.com/en_US/FlashPlatform/reference/actionscript/3/index.html)

Legend: [x] implemented, [~] partial/stub, [ ] not started

**Caveat on what the marks measure.** Almost every entry here is implemented in
handwritten TypeScript under `runtime/flash/ts/` — files that describe themselves
as temporary placeholders to be replaced by IR runtime bodies (`runtime_bodies.rs`;
the only Flash IR body today is `add_any`). Those placeholders serve only the
TypeScript backend. [x] currently conflates three different things: an IR body
usable by every backend, a TS-only placeholder, and "a member with this name
exists" (stored fields the renderer never reads, etc.). Marks below were corrected
against the TS placeholders on 2026-10-17; how the doc should track status is open
(TODO.md: "API coverage docs: what [x] measures").

---

## Top Level

### Types & Constructors
- [x] Array
- [x] Boolean
- [~] Class — `Class(v)` is an identity function (`utils.ts:101`); no class-object semantics
- [~] Date — `date.ts` wraps JS Date with AS3 property names
- [x] Function
- [x] int
- [x] Number
- [x] Object
- [ ] RegExp
- [x] String
- [x] uint
- [~] Vector — plain Array plus `removeAt`/`insertAt` patches (`vector.ts`); no bounds checking, no `fixed`, no base-type coercion
- [~] XML (E4X) — `XML` stores the source string and parses nothing (`xml.ts:135-150`)
- [~] XMLList — stub with property projection

### Global Functions
- [ ] decodeURI / decodeURIComponent
- [ ] encodeURI / encodeURIComponent
- [ ] escape / unescape
- [x] int() / uint() (type coercion)
- [ ] isFinite
- [x] isNaN (resolves to the JS global `isNaN`)
- [ ] isXMLName
- [x] Number() (type coercion)
- [ ] parseFloat / parseInt
- [x] String() (type coercion)
- [ ] trace — only declared (`globals.d.ts:7`), never defined; the backend emits a bare `trace` reference
- [x] typeof

---

## flash.display

### DisplayObject
- [x] Properties: x, y, scaleX, scaleY, rotation, alpha, visible, name, parent, stage, root, transform, loaderInfo, scrollRect, scaleZ
- [~] Properties: width, height, mouseX, mouseY, filters, blendMode, cacheAsBitmap, mask, opaqueBackground, scale9Grid, rotationX/Y/Z, z — plain stored fields (`display.ts:196-288`): width/height are not computed from content bounds and don't adjust scale; `_mouseX` is never written; the renderer ignores filters, blendMode, mask, colorTransform and the 3D properties
- [~] Methods: getBounds, getRect, globalToLocal, localToGlobal, hitTestObject, hitTestPoint — `_getConcatenatedMatrix` (`geom.ts:579`) composes root→leaf in the wrong order for `Matrix.concat`, so any scaled/rotated ancestor gives wrong results; `getBounds` uses the stored width/height; `hitTestObject` compares boxes in two different coordinate spaces
- [ ] Properties: accessibilityProperties

### InteractiveObject
- [~] doubleClickEnabled — stored only; DOUBLE_CLICK is dispatched regardless (`runtime.ts:184`)
- [x] Properties: mouseEnabled, focusRect, tabEnabled, tabIndex, contextMenu
- [ ] Properties: softKeyboardInputAreaOfInterest, needsSoftKeyboard

### DisplayObjectContainer
- [x] Properties: mouseChildren, numChildren, tabChildren
- [x] Methods: addChild, addChildAt, contains, getChildByName, getChildIndex, removeChildren, setChildIndex, swapChildren, swapChildrenAt
- [~] Methods: removeChild, getChildAt, removeChildAt — silently no-op / return undefined where AS3 throws ArgumentError / RangeError (`display.ts:524-546`)
- [ ] ADDED / REMOVED events — never dispatched by add/remove
- [ ] Methods: areInaccessibleObjectsUnderPoint, getObjectsUnderPoint

### Sprite
- [x] Properties: graphics, buttonMode, dropTarget, hitArea, soundTransform, useHandCursor
- [x] Methods: startDrag, stopDrag
- [ ] Methods: startTouchDrag, stopTouchDrag

### MovieClip
- [~] Properties: currentFrame, currentFrameLabel, currentLabel, currentLabels, currentScene, enabled, framesLoaded, isPlaying, scenes, totalFrames, trackAsMenu — no SWF timeline data (frame count, labels, scenes) reaches the runtime, so totalFrames is always 1 and labels/scenes are empty
- [~] Methods: gotoAndPlay, gotoAndStop, nextFrame, nextScene, play, prevFrame, prevScene, stop, addFrameScript — an unknown label silently stays on the current frame (AS3 throws ArgumentError); nextScene/prevScene don't move without labels

### Stage
- [x] Properties: color, focus, fullScreenHeight, fullScreenSourceRect, fullScreenWidth, showDefaultContextMenu, stageFocusRect, stageHeight, stageWidth
- [~] Properties: frameRate, align, scaleMode, displayState, quality — stored only; the loop runs once per `requestAnimationFrame` and never reads `frameRate`, and the SWF header frame rate is not passed in
- [x] Methods: invalidate
- [ ] Properties: allowsFullScreen, allowsFullScreenInteractive, contentsScaleFactor, mouseLock, wmodeGPU
- [ ] Methods: addEventListener for stage-specific events

### Shape
- [x] Properties: graphics

### Bitmap
- [~] Properties: bitmapData, pixelSnapping, smoothing — stored, but the renderer never draws Bitmap nodes

### BitmapData
- [x] Properties: width, height, transparent, rect
- [x] Methods: clone, dispose, setPixel, setPixel32, fillRect, lock, unlock
- [~] getPixel, getPixel32 — no x bounds check; out-of-range x reads the next row
- [~] copyPixels — ignores alphaBitmapData/alphaPoint/mergeAlpha and doesn't clip at the destination
- [~] draw — empty no-op; requires a 2D rasteriser to composite IBitmapDrawable onto the pixel buffer
- [ ] Methods: applyFilter, colorTransform, compare, copyChannel, floodFill, generateFilterRect, getColorBoundsRect, getPixels, getVector, histogram, hitTest, merge, noise, paletteMap, perlinNoise, pixelDissolve, scroll, setPixels, setVector, threshold

### SimpleButton
- [x] Properties: downState, enabled, hitTestState, overState, soundTransform, trackAsMenu, upState, useHandCursor

### Loader
- [x] Methods: close, unload, unloadAndStop
- [~] load, loadBytes — `load` fetches a blob, discards it and dispatches COMPLETE with `content` null; `loadBytes` stores the image where nothing reads it
- [x] LoaderInfo properties

### Graphics
- [x] Methods: beginFill, clear, copyFrom, curveTo, drawCircle, drawEllipse, drawPath, drawRect, drawRoundRect, endFill, lineGradientStyle, lineTo, moveTo
- [~] beginBitmapFill — passes a BitmapData (not a CanvasImageSource) to `createPattern` (`runtime.ts:349-356`)
- [~] beginGradientFill — linear gradients ignore matrix rotation
- [~] drawTriangles — ignores uvtData
- [~] lineStyle — ignores caps, joints, scaleMode, miterLimit
- [ ] Methods: beginShaderFill, cubicCurveTo, drawRoundRectComplex, readGraphicsData

### Constants/Enums
- [ ] BlendMode — no class; `blendMode` is a stored string the renderer ignores
- [ ] StageAlign
- [ ] StageScaleMode
- [ ] StageQuality
- [ ] StageDisplayState
- [ ] PixelSnapping
- [ ] LineScaleMode, CapsStyle, JointStyle
- [ ] GradientType, InterpolationMethod, SpreadMethod
- [ ] BitmapDataChannel

---

## flash.events

### EventDispatcher
- [x] addEventListener, removeEventListener, hasEventListener, willTrigger
- [~] dispatchEvent — useCapture listeners also fire in the target phase (`events.ts:81-103`); AS3 runs them only during capture

### Event
- [x] Properties: type, bubbles, cancelable, target, currentTarget, eventPhase
- [x] Methods: clone, formatToString, isDefaultPrevented, preventDefault, stopImmediatePropagation, stopPropagation
- [x] Constants: ACTIVATE, ADDED, ADDED_TO_STAGE, CANCEL, CHANGE, CLEAR, CLOSE, COMPLETE, CONNECT, COPY, CUT, DEACTIVATE, ENTER_FRAME, EXIT_FRAME, FRAME_CONSTRUCTED, INIT, MOUSE_LEAVE, OPEN, REMOVED, REMOVED_FROM_STAGE, RENDER, RESIZE, SCROLL, SELECT, SOUND_COMPLETE, UNLOAD, etc.

### MouseEvent
- [x] Properties: localX, localY, stageX, stageY, relatedObject, ctrlKey, altKey, shiftKey, buttonDown, delta, clickCount
- [x] Methods: updateAfterEvent
- [x] Constants: CLICK, DOUBLE_CLICK, MOUSE_DOWN, MOUSE_MOVE, MOUSE_OUT, MOUSE_OVER, MOUSE_UP, MOUSE_WHEEL, ROLL_OUT, ROLL_OVER, CONTEXT_MENU, MIDDLE_CLICK, MIDDLE_MOUSE_DOWN/UP, RIGHT_CLICK, RIGHT_MOUSE_DOWN/UP, RELEASE_OUTSIDE

### KeyboardEvent
- [x] Properties: charCode, keyCode, keyLocation, ctrlKey, altKey, shiftKey
- [x] Constants: KEY_DOWN, KEY_UP

### FocusEvent
- [x] Properties: relatedObject, shiftKey, keyCode, direction
- [x] Constants: FOCUS_IN, FOCUS_OUT, KEY_FOCUS_CHANGE, MOUSE_FOCUS_CHANGE

### TimerEvent
- [x] Constants: TIMER, TIMER_COMPLETE

### ProgressEvent
- [x] Properties: bytesLoaded, bytesTotal
- [x] Constants: PROGRESS, SOCKET_DATA

### IOErrorEvent
- [x] Constants: IO_ERROR

### SecurityErrorEvent
- [x] Constants: SECURITY_ERROR

### HTTPStatusEvent
- [x] Properties: status, responseHeaders, responseURL
- [x] Constants: HTTP_STATUS, HTTP_RESPONSE_STATUS

### AsyncErrorEvent
- [x] Properties: error
- [x] Constants: ASYNC_ERROR

### TextEvent
- [x] Properties: text
- [x] Constants: LINK, TEXT_INPUT

### ErrorEvent
- [x] Properties: errorID

### Not Implemented
- [ ] TouchEvent (TOUCH_BEGIN, TOUCH_END, TOUCH_MOVE, TOUCH_OUT, TOUCH_OVER, TOUCH_ROLL_OUT, TOUCH_ROLL_OVER, TOUCH_TAP)
- [ ] GestureEvent, TransformGestureEvent, PressAndTapGestureEvent
- [ ] NetStatusEvent
- [ ] StatusEvent
- [ ] SyncEvent
- [ ] FullScreenEvent
- [ ] SampleDataEvent
- [ ] ShaderEvent
- [ ] SoftKeyboardEvent
- [ ] StageVideoEvent
- [ ] VideoEvent
- [ ] DataEvent
- [ ] UncaughtErrorEvent / UncaughtErrorEvents
- [ ] ActivityEvent
- [ ] ContextMenuEvent
- [ ] DRMErrorEvent, DRMStatusEvent
- [ ] IMEEvent
- [ ] AccelerometerEvent, DeviceRotationEvent, GeolocationEvent

---

## flash.text

### TextField
- [ ] Rendering — TextFields are never drawn
- [~] textWidth, textHeight — stored fields left at 0; AS3 computes them
- [~] replaceText — doesn't update numLines or formats
- [x] Properties: text, htmlText, textColor, type, autoSize, multiline, wordWrap, selectable, embedFonts, defaultTextFormat, length, maxChars, restrict, background, backgroundColor, border, borderColor, displayAsPassword, condenseWhite, alwaysShowSelection, antiAliasType, gridFitType, maxScrollH, maxScrollV, scrollH, scrollV, bottomScrollV, mouseWheelEnabled, numLines, caretIndex, selectionBeginIndex, selectionEndIndex, sharpness, thickness, styleSheet, useRichTextClipboard
- [x] Methods: appendText, getTextFormat, setTextFormat, replaceSelectedText, setSelection, getCharBoundaries, getCharIndexAtPoint, getLineIndexAtPoint, getLineIndexOfChar, getLineLength, getLineMetrics, getLineOffset, getLineText, getFirstCharInParagraph, getParagraphLength
- [ ] getImageReference — requires parsing htmlText for `<img id="...">` tags and instantiating Bitmap objects for embedded assets; currently throws
- [x] Static: isFontCompatible

### TextFormat
- [x] All properties: align, blockIndent, bold, bullet, color, display, font, indent, italic, kerning, leading, leftMargin, letterSpacing, rightMargin, size, tabStops, target, underline, url

### TextLineMetrics
- [x] Properties: x, width, height, ascent, descent, leading

### StyleSheet
- [x] Methods: clear, getStyle, setStyle, parseCSS
- [~] transform — returns its argument unchanged (`text.ts:150-153`)

### Font
- [x] Properties: fontName, fontStyle, fontType
- [x] Methods: enumerateFonts, registerFont
- [~] hasGlyphs — always returns true; glyph table lookup not implemented

### Constants
- [x] TextFieldType (DYNAMIC, INPUT)
- [x] TextFieldAutoSize (CENTER, LEFT, NONE, RIGHT)
- [x] TextFormatAlign (CENTER, JUSTIFY, LEFT, RIGHT)
- [x] AntiAliasType (ADVANCED, NORMAL)
- [ ] FontStyle, FontType, GridFitType

### Not Implemented
- [ ] StaticText
- [ ] TextSnapshot
- [ ] StageText, StageTextInitOptions
- [ ] flash.text.engine (entire TLF package — TextBlock, TextLine, ElementFormat, FontDescription, etc.)

---

## flash.geom

- [x] Point — full (x, y, length, add, clone, distance, equals, interpolate, normalize, offset, polar, subtract, etc.)
- [x] Rectangle — full (x, y, width, height, top, bottom, left, right, contains, containsPoint, containsRect, inflate, intersection, intersects, isEmpty, offset, union, etc.)
- [x] Matrix — full (a, b, c, d, tx, ty, clone, concat, createBox, createGradientBox, deltaTransformPoint, identity, invert, rotate, scale, transformPoint, translate)
- [x] ColorTransform — full (multipliers, offsets, color property)
- [x] Transform — concatenatedMatrix, concatenatedColorTransform, matrix, colorTransform
- [ ] Matrix3D
- [ ] Vector3D
- [ ] PerspectiveProjection
- [ ] Orientation3D
- [ ] Utils3D

---

## flash.filters

- [x] BitmapFilter (base)
- [x] BlurFilter
- [x] DropShadowFilter
- [x] GlowFilter
- [x] BevelFilter
- [x] ConvolutionFilter
- [x] ColorMatrixFilter
- [ ] DisplacementMapFilter — no class
- [ ] GradientBevelFilter — no class
- Note: filter classes are data holders only; the renderer does not apply filters
- [x] GradientGlowFilter
- [ ] ShaderFilter
- [ ] BitmapFilterQuality, BitmapFilterType constants

---

## flash.media

### Sound
- [x] Properties: bytesLoaded, bytesTotal, id3, isBuffering, isURLInaccessible, length, url
- [~] play — returns a silent dead SoundChannel; audio.ts exists but is not wired to Sound
- [~] load — empty body; no fetch, no bytesLoaded updates, no COMPLETE event
- [~] extract — returns 0; PCM extraction not implemented
- [~] close — no-op (derivative of load stub)

### SoundChannel
- [x] Properties: leftPeak, rightPeak, position, soundTransform
- [~] stop — dispatches SOUND_COMPLETE (`media.ts:78`; wrong — AS3 fires it only on natural completion, not stop); no audio to stop anyway

### SoundTransform
- [x] Properties: volume, pan, leftToLeft, leftToRight, rightToLeft, rightToRight

### SoundMixer
- [~] computeSpectrum — empty no-op; no FFT/analyser wired up
- [~] stopAll — empty no-op (no audio state to stop)

### SoundLoaderContext
- [x] Properties: bufferTime, checkPolicyFile

### ID3Info
- [x] Properties: album, artist, comment, genre, songName, track, year

### Not Implemented
- [~] Microphone (stub)
- [ ] Camera
- [~] Video (stub)
- [ ] StageVideo
- [ ] StageWebView
- [ ] AudioDeviceManager
- [ ] H264VideoStreamSettings, VideoStreamSettings

---

## flash.net

### URLRequest
- [x] Properties: url, method, data, contentType, requestHeaders, digest

### URLRequestHeader
- [x] Properties: name, value

### URLLoader
- [x] Properties: data, dataFormat
- [~] close — empty no-op (`net.ts:136`)
- [~] load — ignores `request.data`, `requestHeaders`, `contentType`; BINARY yields an ArrayBuffer, not a ByteArray; VARIABLES is treated as text

### URLLoaderDataFormat
- [x] Constants: TEXT, BINARY, VARIABLES

### SharedObject
- [x] Properties: data, size
- [~] Methods: clear, flush, getLocal — data is stored as JSON, so class instances, Date, ByteArray and Dictionary values don't round-trip
- [ ] getRemote, deleteAll, defaultObjectEncoding

### FileReference
- [x] Properties: creationDate, modificationDate, name, size
- [~] cancel — empty no-op (`net.ts:204`)
- [~] save — JSON-stringifies any non-string data, so ByteArray/XML are saved wrong (`net.ts:212-215`)
- [~] browse — returns false without opening a file dialog; implement with <input type="file">
- [~] download — empty no-op; should fetch URL and trigger browser download

### FileFilter
- [x] Properties: description, extension, macType

### Not Implemented
- [ ] Socket, XMLSocket, SecureSocket, ServerSocket
- [ ] NetConnection, NetStream, NetGroup
- [ ] LocalConnection
- [ ] URLStream, URLVariables
- [ ] URLRequestDefaults, URLRequestMethod
- [ ] Responder
- [ ] ObjectEncoding (constants only, no AMF)
- [ ] DatagramSocket
- [ ] NetworkInfo, NetworkInterface, InterfaceAddress

---

## flash.ui

### Keyboard
- [x] Key code constants (A-Z, 0-9, F1-F12, arrows, modifiers, numpad, punctuation)
- [x] Methods: isAccessible

### Mouse
- [x] Properties: cursor, supportsCursor, supportsNativeCursor
- [x] Methods: hide, show, registerCursor, unregisterCursor

### ContextMenu
- [x] Properties: customItems
- [x] Methods: hideBuiltInItems, clone

### ContextMenuItem
- [x] Properties: caption, enabled, separatorBefore, visible
- [x] Methods: clone

### Not Implemented
- [ ] GameInput, GameInputControl, GameInputDevice
- [ ] Multitouch, MultitouchInputMode
- [ ] MouseCursorData
- [ ] KeyboardType, KeyLocation (constants only)

---

## flash.utils

### ByteArray
- [x] Properties: length, bytesAvailable, position, endian, objectEncoding
- [x] Methods: read*/write* (Boolean, Byte, Double, Float, Int, Short, UTF, UTFBytes, UnsignedByte, UnsignedInt, UnsignedShort, MultiByte, Object)
- [x] Methods: clear, deflate, inflate, uncompress, toString
- [~] compress — sets `position = 0`; AS3 leaves it at the end of the array
- [ ] `[]` byte access — only a TS index signature, no Proxy behind it, so `ba[i]` is undefined

### Timer
- [x] (via flash.events.TimerEvent dispatch)

### Dictionary
- [~] `Map` subclass wrapped in a Proxy for bracket access (`utils.ts:793`); `weakKeys` is ignored

### Proxy
- [~] Stub

### Endian
- [ ] No class; the strings exist only as private constants in `utils.ts:383-384` and `flash/utils` doesn't export `Endian`

### Global Functions
- [x] getQualifiedClassName
- [x] getQualifiedSuperclassName
- [x] getDefinitionByName
- [~] describeType — returns a plain object of xmlLists, not XML
- [ ] getTimer
- [ ] setTimeout / setInterval / clearTimeout / clearInterval
- [ ] escapeMultiByte / unescapeMultiByte
- [ ] flash_proxy namespace

### Not Implemented
- [ ] CompressionAlgorithm (constants only)
- [x] IDataInput / IDataOutput (abstract classes in `utils.ts`)
- [x] IExternalizable (abstract class in `utils.ts`)

---

## flash.system

### Capabilities
- [x] Static properties: avHardwareDisable, hasAccessibility, hasAudio, hasMP3, hasVideoEncoder, isDebugger, language, localFileReadDisable, manufacturer, os, playerType, screenColor, screenDPI, screenResolutionX/Y, version

### Security
- [x] Constants: LOCAL_TRUSTED, LOCAL_WITH_FILE, LOCAL_WITH_NETWORK, REMOTE
- [x] Properties: sandboxType, exactSettings, disableAVM1Loading
- [~] Methods: allowDomain, allowInsecureDomain, loadPolicyFile, showSettings — empty no-ops (`system.ts`)

### ApplicationDomain
- [x] Methods: getDefinition, hasDefinition
- [x] Static: currentDomain

### LoaderContext
- [x] Properties: checkPolicyFile, applicationDomain

### System
- [~] gc, pause, resume, exit — empty no-ops (`system.ts`)
- [~] totalMemory, freeMemory, privateMemory — always 0
- [~] ime — static field, `null`
- [ ] useCodePage

### IME
- [~] IME (static enabled/conversionMode/isSupported; setCompositionString and doConversion are no-ops), IMEConversionMode constants

### Not Implemented
- [ ] SecurityDomain, SecurityPanel
- [ ] Worker, WorkerDomain, WorkerState
- [ ] MessageChannel, MessageChannelState
- [ ] ImageDecodingPolicy
- [ ] TouchscreenType

---

## flash.errors

- [ ] EOFError
- [ ] IllegalOperationError
- [ ] InvalidSWFError
- [ ] IOError
- [ ] MemoryError
- [ ] ScriptTimeoutError
- [ ] StackOverflowError

---

## flash.external

- [ ] ExternalInterface (callProperty, addCallback, available, objectID, marshallExceptions)

---

## flash.printing

- [ ] PrintJob, PrintJobOptions, PrintJobOrientation, PrintMethod, PrintUIOptions

---

## flash.xml

- [ ] XMLDocument
- [ ] XMLNode
- [ ] XMLNodeType

---

## flash.accessibility

- [ ] Accessibility
- [ ] AccessibilityImplementation
- [ ] AccessibilityProperties

---

## Packages Not Applicable to Game Decompilation

These packages exist in the AS3 reference but are irrelevant for Flash game lifting:

- `flash.concurrent` — Worker threading (rare in games)
- `flash.crypto` — Cryptographic operations
- `flash.data` — SQLite (AIR only)
- `flash.desktop` — Clipboard, NativeApplication (AIR only)
- `flash.display3D` / `flash.display3D.textures` — Stage3D (separate GPU pipeline)
- `flash.filesystem` — File I/O (AIR only)
- `flash.globalization` — Locale formatting
- `flash.html` — HTMLLoader (AIR only)
- `flash.net.dns` / `flash.net.drm` — DNS/DRM (AIR only)
- `flash.notifications` — Push notifications (AIR only)
- `flash.permissions` — Permission manager (AIR/mobile only)
- `flash.profiler` — Telemetry
- `flash.sampler` — Memory sampling
- `flash.security` — X.509, XML signatures
- `flash.sensors` — Accelerometer, Geolocation (mobile only)
- `flash.text.engine` — TLF text engine (rarely used in games)
- `flash.text.ime` — IME composition
- `flashx.textLayout` — TLF framework
- `fl.*` — Flash IDE components (not in SWFs)
