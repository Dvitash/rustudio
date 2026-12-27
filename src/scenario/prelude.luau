-- The scenario runtime (src/scenario/luau.rs puts __SIDE, __CLIENT and
-- __CONFIG above this and the probe bodies below it). Runs once per Play
-- side at time 0 as harness Luau, and leaves `_G.Scenario` for the
-- scenario's steps: records, checks, waits, captures and the probes.
--
-- Every record is one Output line, `[scenario] {json}`, with the game time
-- (`t`) and the side (`s`); the runner (src/scenario/report.rs) reads them
-- back from the run's result. Numbers are rounded to 1/1000 so equal runs
-- print equal lines.

local HttpService = game:GetService("HttpService")
local RunService = game:GetService("RunService")
local Players = game:GetService("Players")

local config = HttpService:JSONDecode(__CONFIG)
local isClient = __CLIENT > 0

local S = {}
S.side = __SIDE
S.client = __CLIENT
S.name = config.name
S.seed = config.seed
S.args = config.args or {}
S._probeFns = {}

local function finite(n)
	return n == n and n ~= math.huge and n ~= -math.huge
end

local function round(n)
	if not finite(n) then
		return tostring(n)
	end
	local r = math.floor(n * 1000 + 0.5) / 1000
	if r == 0 then
		return 0
	end
	return r
end

local function enc(v, depth)
	depth = depth or 0
	local t = typeof(v)
	if t == "number" then
		return round(v)
	elseif t == "string" or t == "boolean" or t == "nil" then
		return v
	elseif t == "Vector3" then
		return { x = round(v.X), y = round(v.Y), z = round(v.Z) }
	elseif t == "Vector2" then
		return { x = round(v.X), y = round(v.Y) }
	elseif t == "CFrame" then
		local rx, ry, rz = v:ToEulerAnglesXYZ()
		return {
			x = round(v.X),
			y = round(v.Y),
			z = round(v.Z),
			rx = round(math.deg(rx)),
			ry = round(math.deg(ry)),
			rz = round(math.deg(rz)),
		}
	elseif t == "UDim2" then
		return { xs = round(v.X.Scale), xo = v.X.Offset, ys = round(v.Y.Scale), yo = v.Y.Offset }
	elseif t == "Color3" then
		return { r = math.floor(v.R * 255 + 0.5), g = math.floor(v.G * 255 + 0.5), b = math.floor(v.B * 255 + 0.5) }
	elseif t == "EnumItem" then
		return v.Name
	elseif t == "Instance" then
		return v:GetFullName()
	elseif t == "table" then
		if depth > 8 then
			return "<deep>"
		end
		local out = {}
		local n = #v
		if n > 0 then
			for i = 1, n do
				out[i] = enc(v[i], depth + 1)
			end
			return out
		end
		for k, x in pairs(v) do
			out[tostring(k)] = enc(x, depth + 1)
		end
		return out
	end
	return tostring(v)
end
S.encode = enc

local function emit(rec)
	rec.t = round(time())
	rec.s = __SIDE
	local ok, line = pcall(function()
		return HttpService:JSONEncode(rec)
	end)
	if not ok then
		line = HttpService:JSONEncode({ k = "encode_error", t = rec.t, s = __SIDE, kind = tostring(rec.k), err = tostring(line) })
	end
	print("[scenario] " .. line)
end
S._emit = emit

local function same(a, b)
	if type(a) ~= type(b) then
		return false
	end
	if type(a) ~= "table" then
		return a == b
	end
	for k, v in pairs(a) do
		if not same(v, b[k]) then
			return false
		end
	end
	for k in pairs(b) do
		if a[k] == nil then
			return false
		end
	end
	return true
end

--- Records a named value (compared by [[expect]] value = KEY).
function S.record(key, value)
	emit({ k = "value", key = tostring(key), v = enc(value) })
	return value
end

--- A named pass/fail; every check must pass for the scenario to pass.
function S.check(name, ok, detail)
	emit({ k = "check", name = tostring(name), ok = ok and true or false, detail = detail ~= nil and enc(detail) or nil })
	return ok and true or false
end

function S.expectEqual(name, actual, expected)
	local a, e = enc(actual), enc(expected)
	local ok = same(a, e)
	emit({ k = "check", name = tostring(name), ok = ok, actual = a, expected = e })
	return ok
end

function S.fail(name, err)
	emit({ k = "check", name = tostring(name), ok = false, detail = tostring(err) })
end

--- Free text in the run's records (kept out of the determinism check).
function S.note(text)
	emit({ k = "note", text = tostring(text) })
end

--- Polls `fn` until it returns a truthy value (on game time).
function S.waitFor(fn, timeout, interval)
	local deadline = time() + (timeout or 10)
	while true do
		local ok, v = pcall(fn)
		if ok and v then
			return v
		end
		if time() >= deadline then
			return nil
		end
		task.wait(interval or 0.05)
	end
end

local function playerNow(n)
	if isClient then
		return Players.LocalPlayer
	end
	n = n or 1
	return Players:FindFirstChild("Player" .. n) or Players:GetPlayers()[n]
end

--- Player n (the server) or the local player (a client).
function S.player(n, timeout)
	return S.waitFor(function()
		return playerNow(n)
	end, timeout or 10)
end

--- Waits for a player's character: character, Humanoid, HumanoidRootPart.
function S.character(player, timeout)
	if type(player) == "number" or player == nil then
		player = S.player(player, timeout)
	end
	if not player then
		return nil
	end
	local ch = S.waitFor(function()
		local c = player.Character
		return c and c:FindFirstChildOfClass("Humanoid") and c:FindFirstChild("HumanoidRootPart") and c
	end, timeout or 10)
	if not ch then
		return nil
	end
	return ch, ch:FindFirstChildOfClass("Humanoid"), ch:FindFirstChild("HumanoidRootPart")
end

local function guiPath(obj)
	local full = obj:GetFullName()
	local i = string.find(full, "PlayerGui.", 1, true)
	if i then
		return string.sub(full, i + 10)
	end
	return full
end

local function playerGui()
	local lp = Players.LocalPlayer
	return lp and lp:FindFirstChildOfClass("PlayerGui")
end

--- Visible GuiObjects under the PlayerGui: path, class, rectangle, text.
function S.gui(filter, limit)
	local out = {}
	local pg = playerGui()
	if not pg then
		return out
	end
	limit = limit or 60
	local function walk(inst, shown)
		for _, c in ipairs(inst:GetChildren()) do
			local vis = shown
			if c:IsA("LayerCollector") then
				vis = shown and c.Enabled
			elseif c:IsA("GuiObject") then
				vis = shown and c.Visible
			end
			if vis and c:IsA("GuiObject") then
				local p = guiPath(c)
				if (not filter or string.find(p, filter, 1, true)) and #out < limit then
					local e = {
						path = p,
						class = c.ClassName,
						pos = enc(c.AbsolutePosition),
						size = enc(c.AbsoluteSize),
						z = c.ZIndex,
						active = c.Active,
					}
					if c:IsA("TextLabel") or c:IsA("TextButton") or c:IsA("TextBox") then
						e.text = c.Text
					end
					table.insert(out, e)
				end
			end
			if vis then
				walk(c, vis)
			end
		end
	end
	walk(pg, true)
	table.sort(out, function(a, b)
		return a.path < b.path
	end)
	return out
end

local function focusPath()
	local ok, tb = pcall(function()
		return game:GetService("UserInputService"):GetFocusedTextBox()
	end)
	return ok and tb and guiPath(tb) or nil
end

local function menuOpen()
	local ok, v = pcall(function()
		return game:GetService("GuiService").MenuIsOpen
	end)
	return ok and v or false
end

local function characterState(player)
	local ch = player and player.Character
	if not ch then
		return nil
	end
	local st = {}
	local hum = ch:FindFirstChildOfClass("Humanoid")
	local root = ch:FindFirstChild("HumanoidRootPart")
	if root then
		st.pos = enc(root.Position)
		st.vel = enc(root.AssemblyLinearVelocity)
	end
	if hum then
		st.state = hum:GetState().Name
		st.health = round(hum.Health)
		st.floor = hum.FloorMaterial.Name
		st.move = enc(hum.MoveDirection)
	end
	return st
end

--- The game's state now (GUI, character, focus, menu) under a name.
function S.capture(name)
	local rec = { k = "capture", name = tostring(name or "capture") }
	if isClient then
		rec.gui = S.gui(nil, 80)
		rec.focus = focusPath()
		rec.menu = menuOpen()
		rec.character = characterState(Players.LocalPlayer)
	else
		local players = {}
		for _, p in ipairs(Players:GetPlayers()) do
			players[p.Name] = characterState(p) or {}
		end
		rec.players = players
	end
	emit(rec)
end

--- Ends the session now with `value` (the server only).
function S.done(value)
	emit({ k = "done", v = enc(value) })
	if not isClient then
		game:GetService("StudioTestService"):EndTest(enc(value) or true)
	end
end

function S._step(name, fn)
	emit({ k = "step", name = name, ev = "start" })
	local ok, err = pcall(fn)
	if ok then
		emit({ k = "step", name = name, ev = "end" })
	else
		emit({ k = "check", name = "step " .. name, ok = false, detail = tostring(err) })
	end
end

-- ------------------------------------------------------------- probes

local function resolveTarget(spec)
	if string.sub(spec, 1, 10) == "@character" then
		local n = tonumber(string.sub(spec, 12)) or 1
		local p = playerNow(n)
		return p and p.Character
	end
	local inst = game
	for part in string.gmatch(spec, "[^%.]+") do
		inst = inst and inst:FindFirstChild(part)
	end
	return inst
end

local function physicsOf(inst)
	local part = inst
	local hum
	if inst:IsA("Model") then
		hum = inst:FindFirstChildOfClass("Humanoid")
		part = inst:FindFirstChild("HumanoidRootPart") or inst.PrimaryPart or inst:FindFirstChildWhichIsA("BasePart")
	end
	local out = {}
	if part and part:IsA("BasePart") then
		out.pos = enc(part.Position)
		out.vel = enc(part.AssemblyLinearVelocity)
		out.spin = enc(part.AssemblyAngularVelocity)
		out.anchored = part.Anchored
	end
	if hum then
		out.state = hum:GetState().Name
		out.floor = hum.FloorMaterial.Name
		out.move = enc(hum.MoveDirection)
		out.health = round(hum.Health)
	end
	return out
end

local function animatorOf(inst)
	local holder = inst:FindFirstChildOfClass("Humanoid") or inst:FindFirstChildOfClass("AnimationController")
	return holder and holder:FindFirstChildOfClass("Animator")
end

local function tracksOf(inst)
	local animator = animatorOf(inst)
	if not animator then
		return {}
	end
	local out = {}
	for _, tr in ipairs(animator:GetPlayingAnimationTracks()) do
		table.insert(out, {
			name = tr.Name,
			id = tr.Animation and tr.Animation.AnimationId or nil,
			weight = round(tr.WeightCurrent),
			speed = round(tr.Speed),
			time = round(tr.TimePosition),
			looped = tr.Looped,
			priority = tr.Priority.Name,
		})
	end
	table.sort(out, function(a, b)
		return (a.name .. (a.id or "")) < (b.name .. (b.id or ""))
	end)
	return out
end

local heartbeat = { n = 0, sum = 0, max = 0 }
local heartbeatOn = false

local PROBES = {}

function PROBES.physics(p)
	local out = {}
	for _, spec in ipairs(p.targets) do
		local inst = resolveTarget(spec)
		out[spec] = inst and physicsOf(inst) or "missing"
	end
	return out
end

function PROBES.animation(p)
	local out = {}
	for _, spec in ipairs(p.targets) do
		local inst = resolveTarget(spec)
		out[spec] = inst and tracksOf(inst) or "missing"
	end
	return out
end

function PROBES.gui(p)
	return { visible = S.gui(p.filter, p.limit), focus = focusPath(), menu = menuOpen() }
end

function PROBES.timing(_p)
	local h = heartbeat
	local r = {
		frames = h.n,
		mean_ms = h.n > 0 and round(h.sum / h.n * 1000) or 0,
		max_ms = round(h.max * 1000),
	}
	h.n, h.sum, h.max = 0, 0, 0
	return r
end

function PROBES.value(p)
	return enc(S._probeFns[p.name]())
end

local function watchAnimations(ch)
	local hum = ch:WaitForChild("Humanoid", 10)
	local animator = hum and (hum:FindFirstChildOfClass("Animator") or hum:WaitForChild("Animator", 5))
	if animator then
		animator.AnimationPlayed:Connect(function(track)
			emit({ k = "anim", name = track.Name, id = track.Animation and track.Animation.AnimationId or nil })
		end)
	end
end

local function watchCharacter(ch)
	local hum = ch:WaitForChild("Humanoid", 10)
	if not hum then
		return
	end
	emit({ k = "spawn", character = ch.Name })
	hum.StateChanged:Connect(function(old, new)
		emit({ k = "state", old = old.Name, new = new.Name })
	end)
	if config.anim_events then
		watchAnimations(ch)
	end
end

local function watchInput()
	local UIS = game:GetService("UserInputService")
	local followed = {
		[Enum.UserInputType.Keyboard] = true,
		[Enum.UserInputType.MouseButton1] = true,
		[Enum.UserInputType.MouseButton2] = true,
		[Enum.UserInputType.MouseButton3] = true,
		[Enum.UserInputType.Touch] = true,
		[Enum.UserInputType.Gamepad1] = true,
	}
	local function guiAt(x, y)
		local pg = playerGui()
		if not pg then
			return nil
		end
		local ok, list = pcall(function()
			return pg:GetGuiObjectsAtPosition(x, y)
		end)
		if not ok or not list then
			return nil
		end
		for _, o in ipairs(list) do
			if o.Active or o:IsA("GuiButton") or o:IsA("TextBox") then
				return guiPath(o)
			end
		end
		return list[1] and guiPath(list[1]) or nil
	end
	local function bound(input)
		local ok, info = pcall(function()
			return game:GetService("ContextActionService"):GetAllBoundActionInfo()
		end)
		if not ok or type(info) ~= "table" then
			return nil
		end
		local names = {}
		for name, a in pairs(info) do
			for _, it in ipairs(a.inputTypes or {}) do
				if it == input.KeyCode or it == input.UserInputType then
					table.insert(names, tostring(name))
					break
				end
			end
		end
		table.sort(names)
		return #names > 0 and names or nil
	end
	local function on(phase)
		return function(input, gp)
			local ty = input.UserInputType
			if not followed[ty] then
				return
			end
			local rec = { k = "input", phase = phase, type = ty.Name, gp = gp and true or false }
			if ty == Enum.UserInputType.Keyboard or ty == Enum.UserInputType.Gamepad1 then
				rec.key = input.KeyCode.Name
			else
				rec.pos = enc(Vector2.new(input.Position.X, input.Position.Y))
				rec.gui = guiAt(input.Position.X, input.Position.Y)
			end
			rec.focus = focusPath()
			rec.menu = menuOpen()
			if phase == "began" then
				rec.bound = bound(input)
			end
			emit(rec)
		end
	end
	UIS.InputBegan:Connect(on("began"))
	UIS.InputEnded:Connect(on("ended"))
	UIS.TextBoxFocused:Connect(function(tb)
		emit({ k = "focus", ev = "focused", path = guiPath(tb) })
	end)
	UIS.TextBoxFocusReleased:Connect(function(tb)
		emit({ k = "focus", ev = "released", path = guiPath(tb) })
	end)
end

function S._start()
	if isClient then
		if config.input_watch then
			watchInput()
		end
		-- At Play time zero the client VM can precede LocalPlayer. Do not
		-- block the scheduled probes while waiting for the player's first spawn.
		task.spawn(function()
			local lp = S.player()
			if not lp then
				S.fail("watch character", "LocalPlayer did not arrive")
				return
			end
			local watching
			local function attach(ch)
				if ch ~= watching then
					watching = ch
					task.spawn(watchCharacter, ch)
				end
			end
			lp.CharacterAdded:Connect(attach)
			if lp.Character then
				attach(lp.Character)
			end
		end)
	else
		Players.PlayerAdded:Connect(function(p)
			emit({ k = "player", ev = "added", name = p.Name })
		end)
		Players.PlayerRemoving:Connect(function(p)
			emit({ k = "player", ev = "removing", name = p.Name })
		end)
		emit({ k = "ready", players = #Players:GetPlayers() })
	end
	for _, p in ipairs(config.probes or {}) do
		if p.kind == "timing" and not heartbeatOn then
			heartbeatOn = true
			RunService.Heartbeat:Connect(function(dt)
				local h = heartbeat
				h.n += 1
				h.sum += dt
				if dt > h.max then
					h.max = dt
				end
			end)
		end
		task.spawn(function()
			local fn = PROBES[p.kind]
			local function sample()
				local ok, data = pcall(fn, p)
				if ok then
					emit({ k = "probe", name = p.name, kind = p.kind, v = data })
				else
					emit({ k = "probe_error", name = p.name, err = tostring(data) })
				end
			end
			if p.at and #p.at > 0 then
				for _, at in ipairs(p.at) do
					local d = at - time()
					if d > 0 then
						task.wait(d)
					end
					sample()
				end
			else
				local d = (p.from or 0) - time()
				if d > 0 then
					task.wait(d)
				end
				while true do
					sample()
					task.wait(p.every)
				end
			end
		end)
	end
end

_G.Scenario = S
