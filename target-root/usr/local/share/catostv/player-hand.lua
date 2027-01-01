-- CatosTV: the Wii hand in the film players; a finger and a mouse do the same.
--
-- CatosTV's own player (catfyn-osd.lua) and CatTube's were made for OK, the
-- arrows and Back, and draw the same controls in the same places. This adds
-- what a hand does with them:
--
--   a tap     on the film brings the controls, and the next one pauses; on a
--             button, a row or the card it presses that; beside a list or the
--             volume panel it closes them
--   pointing  chooses what is under the hand, while the controls show. They
--             don't come because it moves
--   holding   on the bar takes the position along, and the film goes there
--             when it is let go of; a list is pulled; so is the volume
--
--   dofile("/usr/local/share/catostv/player-hand.lua")({
--     now     = function() return what shows: {
--                 shown, buttons = { { x, y, w, h }, … },   the controls
--                 menu = { items, index, first },           a list
--                 card = { x, y }, vol = { pct, more } } end,
--     choose  = function(what, i) "bar", "button", "card" or "row" number i,
--     press   = function(what, i) the same, and "film",
--     volume  = function(key) "up", "down", "ok", "left" or "back",
--     back    = function() the Back key,
--     preview = function(seconds) where the bar is held; nil: no longer,
--     stay    = function() the controls are in use,
--     draw    = function() draw again,
--     film    = { step, pull } what pulling the film itself does,
--     more    = function(add) what else there is: add(x, y, w, h, spot),
--   })
--
-- A spot is a place on the 1920x1080 canvas and what it does:
--   over() chosen · tap(x, y) pressed · hold(x, y) held there, done(x, y) let
--   go of · pull(n) taken along by n times `step` down (or up, if negative)

local mp = require "mp"

local W, H = 1920, 1080
-- As drawn by both players.
local BAR = { x = 120, y = 874, w = 1680 }
local LIST = { x = 1300, y = 140, w = 540, head = 96, row = 66, rows = 9 }
local CARD = { w = 720, h = 200, second = 522 }
local VOLUME = { x = W - 42 - 96, y = 330, w = 96, h = 420, level = 105, high = 240 }

-- Further than this, and a press is none any more.
local STRAYS = 24

return function(p)
    local held = nil -- { spot, x, y (of the last pull), from = { x, y }, strayed }

    local function spots()
        local now = p.now()
        local all = {}
        local function add(x, y, w, h, spot)
            spot.x, spot.y, spot.w, spot.h = x, y, w, h
            all[#all + 1] = spot
        end
        -- Choose it, and press it.
        local function item(what, i)
            return {
                over = function() p.choose(what, i) end,
                tap = function() p.press(what, i) end,
            }
        end

        local film = p.film or {}
        add(0, 0, W, H, { tap = function() p.press("film") end, step = film.step, pull = film.pull })
        if now.shown then
            local dur = mp.get_property_number("duration", 0)
            local function at(x)
                return dur * math.max(0, math.min(1, (x - BAR.x) / BAR.w))
            end
            local bar = item("bar")
            bar.tap = nil
            if dur > 0 then
                bar.hold = function(x) p.preview(at(x)) end
                bar.done = function(x)
                    mp.commandv("seek", at(x), "absolute")
                    p.preview(nil)
                end
            end
            -- With room for a hand: from above the bar to the times below it.
            add(BAR.x - 40, BAR.y - 30, BAR.w + 80, 92, bar)
            for i, b in ipairs(now.buttons or {}) do
                add(b.x - 8, b.y - 12, b.w + 16, H - b.y + 12, item("button", i))
            end
        end
        if p.more then p.more(add) end
        local m = now.menu
        if m and m.items then
            local first = m.first or 1
            local n = math.min(LIST.rows, #m.items - first + 1)
            local function pull(by)
                m.first = math.max(1, math.min(#m.items - LIST.rows + 1, (m.first or 1) - by))
                m.index = math.max(m.first, math.min(m.first + LIST.rows - 1, m.index))
                p.draw()
            end
            add(0, 0, W, H, { tap = p.back })
            add(LIST.x, LIST.y, LIST.w, LIST.head + n * LIST.row + 24, { step = LIST.row, pull = pull })
            for row = 0, n - 1 do
                local one = item("row", first + row)
                one.step, one.pull = LIST.row, pull
                add(LIST.x, LIST.y + LIST.head + row * LIST.row, LIST.w, LIST.row, one)
            end
        end
        if now.card then
            local x, y = now.card.x, now.card.y
            add(x, y, CARD.w, CARD.h, item("card", 1))
            add(x + CARD.second - 7, y + 112, CARD.w - CARD.second + 7, CARD.h - 112, item("card", 2))
        end
        if now.vol then
            local v = VOLUME
            local function key(k) return { tap = function() p.volume(k) end } end
            add(0, 0, W, H, key("back"))
            add(v.x - 20, v.y, v.w + 62, v.h, {
                tap = function(_, y)
                    local top = v.y + v.level + v.high * (1 - now.vol.pct / 100)
                    p.volume(y < top and "up" or "down")
                end,
                step = v.high * 0.05,
                pull = function(by)
                    for _ = 1, math.min(3, math.abs(by)) do
                        p.volume(by < 0 and "up" or "down")
                    end
                end,
            })
            add(v.x - 20, v.y, v.w + 62, v.level - 8, key("ok"))
            if now.vol.more then
                add(v.x - 440, v.y + v.h - 90, 420, 105, key("left"))
            end
        end
        return all
    end

    -- On the canvas; nil before there is a picture.
    local function place(x, y)
        local w, h = mp.get_osd_size()
        if not w or w <= 0 or h <= 0 then return nil end
        return math.max(0, math.min(W - 1, x * W / w)), math.max(0, math.min(H - 1, y * H / h))
    end

    local function spot_at(x, y)
        local all = spots()
        for i = #all, 1, -1 do
            local s = all[i]
            if x >= s.x and x < s.x + s.w and y >= s.y and y < s.y + s.h then return s end
        end
    end

    local stayed = 0
    local function stay()
        if mp.get_time() - stayed > 0.25 then
            stayed = mp.get_time()
            p.stay()
        end
    end

    -- The controls don't go while something is held.
    local watch = mp.add_periodic_timer(1, function() if held then p.stay() end end)
    watch:kill()

    local function down(x, y)
        local s = spot_at(x, y)
        held = { spot = s, x = x, y = y, from = { x, y } }
        watch:resume()
        if s.over then s.over() end
        if s.hold then s.hold(x, y) end
    end

    local function move(x, y)
        local s = held.spot
        if math.abs(x - held.from[1]) > STRAYS or math.abs(y - held.from[2]) > STRAYS then
            held.strayed = true
        end
        if s.hold then s.hold(x, y) end
        if s.pull and held.strayed then
            local n = (y - held.y) / s.step
            n = n < 0 and math.ceil(n) or math.floor(n)
            if n ~= 0 then
                held.y = held.y + n * s.step
                s.pull(n)
            end
        end
    end

    local function up(x, y)
        local h = held
        held = nil
        watch:kill()
        if h.spot.done then
            h.spot.done(x, y)
        elseif h.spot.tap and not h.strayed then
            h.spot.tap(x, y)
        end
    end

    mp.observe_property("mouse-pos", "native", function(_, m)
        if not m then return end
        local x, y = place(m.x, m.y)
        if not x then return end
        if held then
            move(x, y)
        elseif m.hover then
            local now = p.now()
            if not (now.shown or now.menu or now.card) then return end
            local s = spot_at(x, y)
            if s.over then s.over() end
            if now.shown then stay() end
        end
    end)

    -- mpv would take the window along.
    mp.set_property("input-builtin-dragging", "no")
    mp.add_forced_key_binding("MBTN_LEFT", "catostv-hand", function(e)
        local x, y = place(mp.get_mouse_pos())
        if not x then return end
        if e.event == "down" or e.event == "press" then
            down(x, y)
        end
        if (e.event == "up" or e.event == "press") and held then
            if e.canceled then
                held = nil
                watch:kill()
                p.preview(nil)
            else
                up(x, y)
            end
        end
    end, { complex = true })
    -- mpv's own: out of full screen, its menu.
    mp.add_forced_key_binding("MBTN_LEFT_DBL", "catostv-hand-twice", function() end)
    mp.add_forced_key_binding("MBTN_RIGHT", "catostv-hand-back", p.back)
    -- The wheel would change the player's own volume, unseen. (A stick that
    -- scrolls turns it, too.)
    for key, by in pairs({ WHEEL_UP = 1, WHEEL_DOWN = -1 }) do
        mp.add_forced_key_binding(key, "catostv-hand-" .. key, function()
            local now = p.now()
            if now.vol then
                p.volume(by > 0 and "up" or "down")
                return
            end
            local x, y = place(mp.get_mouse_pos())
            local s = x and not held and spot_at(x, y)
            if s and s.pull then s.pull(by) end
        end)
    end
end
