local floor = engine.spawn_cube(0.0, -1.0, 0.0, 0.12, 0.16, 0.22)
engine.set_body_type(floor, "static")

local cube = engine.spawn_cube(0.0, 1.0, 0.0, 0.25, 0.72, 1.0)
engine.set_body_type(cube, "dynamic")
local elapsed = 0.0

return {
    update = function(dt)
        elapsed = elapsed + dt
        engine.set_rotation(cube, 0.25, elapsed, 0.0)
    end
}
