--!strict
-- Where a player is, minute by minute, and how smoothly the game runs. The last report tells where somebody stopped, in a browser and in
-- the App alike. fps: pictures a second since the report before. slow: how many of a hundred pictures took longer than a twentieth of a
-- second. stall: the longest standstill in thousandths of a second.
local Pulse = {}
local MARKS = {.25, .5, 1, 2, 3, 5, 8, 12, 20, 30, 45, 60, 90, 120, 180, 240} -- minutes
local played, spell, frames, late, worst, due = 0, 0, 0, 0, 0, 1
local gap: number?, after = nil, 0

-- The game was put away and is looked at again: the gap was no standstill.
function Pulse.away() gap = nil end
-- dt: the time since the picture before, not cut short. Gives back what is to be reported, or nil.
function Pulse.beat(dt: number): {minute: number, fps: number, slow: number, stall: number}?
	if dt <= 0 then return nil end
	if dt >= 1 then -- a standstill or put away: whoever tells the time says so within the next moments
		gap, after = if dt < 8 then dt else nil, 0
		return nil
	end
	if gap then
		after += dt
		if after > .6 then
			worst = math.max(worst, gap)
			gap = nil
		end
	end
	played += dt
	spell += dt
	frames += 1
	worst = math.max(worst, dt)
	if dt > .05 then late += 1 end
	local mark = MARKS[due]
	if not mark or played < mark * 60 then return nil end
	local report = {
		minute = mark, fps = math.floor(frames / spell + .5),
		slow = math.floor(late * 100 / frames + .5), stall = math.floor(worst * 1000),
	}
	due += 1
	spell, frames, late, worst = 0, 0, 0, 0
	return report
end
return Pulse
