--!nonstrict
-- Every sound of a game. The same sound is heard once per gap, all of them share a budget, and one song at a time follows how loud
-- it should be. Categories: "sfx" and "bgm".
--
--   Sound.start(api, {songs={night=.3}, gaps={tap=.04}})
--
-- songs: how loud each song is. gaps: seconds before the same sound may be heard again (gap for the ones not named).
local Sound: any = {on = {sfx = true, bgm = true}, songs = {}, gaps = {}, gap = .06, crowd = 7, mute = false, low = 1}
local audio: any
local at, loops = {}, {}
local now, heat, count, duck, level = 0, 0, 0, 0, 0
local music: any

function Sound.start(api: any, options: any)
	audio = api.audio
	for k, v in options or {} do Sound[k] = v end
	Sound.apply()
end
-- After a change of Sound.on.
function Sound.apply()
	audio.setCategoryVolume("sfx", if Sound.on.sfx then 1 else 0)
	audio.setCategoryVolume("bgm", if Sound.on.bgm then 1 else 0)
end
local function heard(name: string, volume: number): boolean
	if not Sound.on.sfx or Sound.mute then return false end
	if now - (at[name] or -9) < (Sound.gaps[name] or Sound.gap) then return false end
	if heat > Sound.crowd and volume < .5 then return false end
	heat += 1
	count += 1
	at[name] = now
	return true
end
function Sound.play(name: string, volume: number?, speed: number?)
	if not heard(name, volume or .5) then return end
	audio.play("audio://" .. name, {
		volume = math.clamp(volume or .5, 0, 1), category = "sfx",
		speed = (speed or 1) * (1 + ((count * 37) % 13 - 6) * .006), -- never quite the same twice
	})
end
-- A sound that goes on (an engine, the wind): made the first time, then only louder and faster.
function Sound.hum(name: string, volume: number, speed: number?)
	volume = if Sound.mute or not Sound.on.sfx then 0 else math.clamp(volume, 0, 1)
	local loop = loops[name]
	if not loop then
		if volume < .01 then return end
		loop = {h = audio.loop("audio://" .. name, {volume = 0, category = "sfx"}), v = 0, s = 1}
		loops[name] = loop
	end
	local s = speed or 1
	if math.abs(volume - loop.v) > .012 or math.abs(s - loop.s) > .02 then
		loop.v, loop.s = volume, s
		audio.set(loop.h, {volume = volume, speed = s})
	end
end
function Sound.song(name: string?)
	if Sound.name == name then return end
	if music then audio.stop(music) end
	Sound.name, level = name, 0
	music = if name then audio.loop("audio://" .. name, {volume = 0, category = "bgm"}) else nil
end
-- The song steps back for t seconds, so that something else is heard.
function Sound.hush(t: number) duck = math.max(duck, t) end
function Sound.update(dt: number)
	now += dt
	heat = math.max(0, heat - dt * 12)
	duck = math.max(0, duck - dt)
	if not music then return end
	local want = (Sound.songs[Sound.name] or .3) * (if duck > 0 then .3 else 1) * Sound.low
	if math.abs(want - level) > .004 then
		level += (want - level) * math.min(1, dt * 2.5)
		audio.set(music, {volume = level})
	end
end
return Sound
