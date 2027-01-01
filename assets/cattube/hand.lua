
-- ------------------------------------------------------------ the hand

-- Added by CatosTV (scripts/fetch-cattube.sh) to CatTube's player: the Wii
-- hand, a finger or a mouse. What a tap, pointing and holding do is in
-- player-hand.lua; this tells it what CatTube shows, and where.
--
-- It relies on these lines above. The build stops when one of them is gone:
-- then a new CatTube wants a look at this file.
--= local function rect(a, x, y, w, h, r)
--= local function render()
--= render_menu = function(a)
--= local function pause_index()
--= local function visible_buttons()
--= local function menu_pick()
--= local function comments_moved()
--= local function card_box()
--= local function card_ok()
--= local function vol_key(k)
--= local function notify()
--= local function hide()
--= local function arm_hide()
--= local function show()
--= local function related_move()
--= local function related_open()
--= local function related_key(key)
--= local function on_back()
--= local tx, ty, tw, th = 120, 874, 1680, 8
--= local by = 952
--= rect(a, x, by, widths[i], bh, bh / 2)
--= local px, py, pw = 1300, 140, 540
--= local rh, visible = 66, 9
--= local px, py, pw, ph = 1160, 60, 700, 740
--= local RW, RH, RGAP, RX = 390, 219, 40, 120
--= local RCOLS, RROWS, RY, RSTEP = 4, 2, 400, 320
do
    local found, hand = pcall(dofile, "/usr/local/share/catostv/player-hand.lua")
    if found then
        local drawn = {} -- where the visible buttons are: { x, y, w, h }
        local draw_rect = rect
        rect = function(a, x, y, w, h, r)
            if y == 952 then drawn[#drawn + 1] = { x = x, y = y, w = w, h = h } end
            return draw_rect(a, x, y, w, h, r)
        end

        -- The bar is drawn where the hand holds it.
        local seek_at = nil
        local number, draw = mp.get_property_number, render
        render = function()
            drawn = {}
            if seek_at then
                mp.get_property_number = function(name, ...)
                    if name == "time-pos" then return seek_at end
                    return number(name, ...)
                end
            end
            draw()
            mp.get_property_number = number
        end

        -- A long list stays where it is as long as the chosen row is in sight.
        local draw_menu = render_menu
        render_menu = function(a)
            local all, rows = menu, 9
            if all.kind == "comments" or #all.items <= rows then return draw_menu(a) end
            local first = math.max(all.first or 1, all.index - rows + 1)
            first = math.max(1, math.min(first, all.index, #all.items - rows + 1))
            all.first = first
            menu = { kind = all.kind, title = all.title, index = all.index - first + 1,
                items = { (table.unpack or unpack)(all.items, first, first + rows - 1) } }
            draw_menu(a)
            menu = all
            a:new_event()
            a:append(string.format("{\\an9\\pos(1812,180)\\bord0\\shad0\\fs22\\1c&HFFFFFF&\\1a&H60&}%d / %d",
                all.index, #all.items))
        end

        local function related_pull(n)
            for _ = 1, math.abs(n) do related_key(n > 0 and "up" or "down") end
        end

        local function more(add)
            if menu and menu.kind == "comments" then
                add(0, 0, W, H, { tap = on_back })
                add(1160, 60, 700, 740, { step = 90, pull = function(n)
                    menu.index = math.max(1, math.min(#menu.items, menu.index - n))
                    comments_moved()
                    render()
                end })
            elseif related then
                add(0, 0, W, H, { tap = on_back, step = RSTEP / 2, pull = related_pull })
                -- Ask again, when that went wrong.
                add(0, RY - 150, W, H, { tap = function()
                    if related.error then related_key("ok") end
                end, step = RSTEP / 2, pull = related_pull })
                for i = related_target * RCOLS + 1, math.min(#(related.items or {}), (related_target + RROWS) * RCOLS) do
                    local x = RX + (i - 1) % RCOLS * (RW + RGAP)
                    local y = RY + (math.floor((i - 1) / RCOLS) - related_target) * RSTEP
                    add(x - 10, y - 10, RW + 20, RSTEP - 20, {
                        over = function()
                            if related.index ~= i then
                                related.index = i
                                related_move()
                                render()
                            end
                        end,
                        tap = function()
                            notify()
                            related.index = i
                            related_key("ok")
                        end,
                        step = RSTEP / 2, pull = related_pull,
                    })
                end
            end
        end

        hand({
            now = function()
                local x, y = card_box()
                return { shown = shown and not related, buttons = drawn, vol = vol,
                    menu = menu and menu.kind ~= "comments" and menu or nil,
                    card = card and { x = x, y = y } }
            end,
            choose = function(what, i)
                if what == "bar" and not on_bar then
                    on_bar, scrubs = true, 0
                elseif what == "button" and (on_bar or focus ~= i) then
                    focus, on_bar = i, false
                elseif what == "card" and card.focus ~= i then
                    card.focus = i
                elseif what == "row" and menu.index ~= i then
                    menu.index = i
                else
                    return
                end
                render()
            end,
            press = function(what, i)
                notify()
                if what == "card" then
                    card.focus = i
                    card_ok()
                    return
                elseif what == "row" then
                    menu.index = i
                    menu_pick()
                    return
                elseif not shown then
                    show()
                    return
                end
                focus, on_bar = what == "button" and i or pause_index(), false
                local b = visible_buttons()[focus]
                if b then b.act() end
                render()
                arm_hide()
            end,
            volume = vol_key,
            back = on_back,
            preview = function(seconds)
                seek_at = seconds
                render()
            end,
            stay = arm_hide,
            draw = function() render() end,
            more = more,
            -- The related videos come from below, as with Down.
            film = { step = 160, pull = function(n)
                if n < 0 and not related then
                    notify()
                    hide()
                    related_open()
                end
            end },
        })
    end
end
