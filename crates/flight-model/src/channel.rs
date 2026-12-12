//! What a flight records, named in words that apply to any drone: the log formats map their own
//! fields to these channels.

use serde::Serialize;

/// A value recorded over a flight
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[non_exhaustive]
pub enum Channel {
    // Position
    /// Degrees, NaN without position
    Latitude,
    /// Degrees, NaN without position
    Longitude,
    /// Meters above the takeoff point
    HeightAboveTakeoff,
    /// Meters above sea level
    AltitudeMsl,
    /// Meters above the ground measured by the downward sensors, NaN out of their range
    VisionHeight,

    // Motion
    /// Meters per second along an axis
    Velocity(Axis),
    /// Meters per second over the ground
    HorizontalSpeed,
    /// Meters per second, positive up
    VerticalSpeed,
    /// Degrees clockwise from north, NaN when the aircraft doesn't move
    DirectionOfTravel,

    // Attitude
    /// Degrees, yaw clockwise from north in 0–360
    Attitude(Angle),
    /// Degrees, yaw clockwise from north in 0–360
    Gimbal(Angle),

    // Home
    /// Degrees, NaN until the home point is recorded; it can move during a flight
    HomeLatitude,
    /// Degrees, NaN until the home point is recorded
    HomeLongitude,
    /// Meters, horizontal
    DistanceToHome,
    /// Meters, horizontal, since the start of the log
    DistanceTraveled,
    /// Meters above the home point the aircraft climbs to before it returns, as set
    ReturnHomeHeight,
    /// Meters above takeoff the aircraft may not fly over, as set
    HeightLimit,

    // Batteries
    Battery(BatteryId, BatteryChannel),

    // Remote
    /// From -1 to 1
    Stick(Stick),
    /// Percent
    Signal(Link),

    // Navigation
    Satellites,
    /// From 0 (no position) to 5
    PositionQuality,
    Rtk(RtkChannel),

    // Environment
    /// Meters per second
    WindSpeed,

    // Obstacles
    /// Meters to the nearest obstacle, NaN out of range
    Obstacle(Direction),
    /// Manned aircraft received by ADS-B, from the last report while it holds
    NearbyAircraft,

    // States
    FlightMode,
    GoHomeStatus,
    MotorsOn,
    OnGround,
    GimbalMode,
    RemoteModeSwitch,
    PositionSource,
    RtkSolution,
    /// The direction the wind comes from
    WindDirection,
    Flag(Flag),

    /// Computed from other channels when the model is built
    Derived(Derived),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum Axis {
    North,
    East,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum Angle {
    Pitch,
    Roll,
    Yaw,
}

/// The whole battery, or one of the packs of a drone with two
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum BatteryId {
    Total,
    Pack(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum BatteryChannel {
    /// Percent
    ChargeLevel,
    /// Volts
    Voltage,
    /// Amperes, positive when discharging
    Current,
    /// Degrees Celsius
    Temperature,
    /// Milliampere-hours left
    RemainingCapacity,
    /// Volts of a cell, from 1
    CellVoltage(u8),
    /// Volts between the highest and the lowest cell
    CellDeviation,
    /// Seconds of flight left, as the aircraft estimates them
    FlightTimeLeft,
    /// Seconds the aircraft needs to return home
    ReturnTime,
    /// Percent of charge the aircraft needs to return home
    ReturnCharge,
    /// Percent of charge the aircraft needs to land where it is
    LandCharge,
    /// Percent of charge of the low battery warning, as the pilot set it
    LowWarning,
    /// Percent of charge of the critical battery warning, as the pilot set it
    CriticalWarning,
}

/// The sticks, named after what they do in the usual mode 2
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum Stick {
    /// Right stick, horizontal
    Roll,
    /// Right stick, vertical
    Pitch,
    /// Left stick, vertical
    Throttle,
    /// Left stick, horizontal
    Yaw,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum Link {
    /// From the remote to the aircraft
    Uplink,
    /// From the aircraft to the remote
    Downlink,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum RtkChannel {
    /// Meters, standard deviation
    LatitudeDeviation,
    /// Meters, standard deviation
    LongitudeDeviation,
    /// Meters, standard deviation
    AltitudeDeviation,
    Satellites,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum Direction {
    Front,
    Back,
    Left,
    Right,
    Up,
    Down,
}

/// Conditions the aircraft reports as on or off
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum Flag {
    CompassError,
    Vibrating,
    OutOfLimit,
    MotorBlocked,
    NotEnoughForce,
    LowBattery,
    CriticalBattery,
    AvoidingObstacle,
    Braking,
    NearDistanceLimit,
    NearHeightLimit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum Derived {
    /// Meters per second, horizontal and vertical
    Speed3d,
    /// Watts drawn from the battery
    BatteryPower,
    /// Watt-hours drawn since the start of the log
    EnergyUsed,
    /// Meters above the ground under the aircraft, from elevation data out of the log
    HeightAboveGround,
    /// Meters of the ground under the aircraft above the ground at the takeoff, from elevation
    /// data out of the log
    GroundHeight,
}

/// What a channel measures, to show it in the user's units
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Quantity {
    /// Degrees of latitude or longitude
    Coordinate,
    /// Meters
    Length,
    /// Meters per second
    Speed,
    /// Degrees
    Angle,
    /// Volts
    Voltage,
    /// Amperes
    Current,
    /// Degrees Celsius
    Temperature,
    /// Milliampere-hours
    Charge,
    /// Watts
    Power,
    /// Watt-hours
    Energy,
    /// Seconds
    Duration,
    Percent,
    Count,
    /// A value from a list: flight mode, status
    State,
}

impl Quantity {
    /// The unit values are stored in
    pub fn unit(self) -> &'static str {
        match self {
            Quantity::Coordinate | Quantity::Angle => "°",
            Quantity::Length => "m",
            Quantity::Speed => "m/s",
            Quantity::Voltage => "V",
            Quantity::Current => "A",
            Quantity::Temperature => "°C",
            Quantity::Charge => "mAh",
            Quantity::Power => "W",
            Quantity::Energy => "Wh",
            Quantity::Duration => "s",
            Quantity::Percent => "%",
            Quantity::Count | Quantity::State => "",
        }
    }
}

/// How a channel is stored and read
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum ChannelKind {
    /// One value per frame, interpolated between frames
    Sampled,
    /// A value that holds until the next change
    State,
}

/// How to show and read a channel
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelInfo {
    pub quantity: Quantity,
    pub kind: ChannelKind,
    /// Decimals shown
    pub precision: u8,
    /// An angle that wraps at 360°: interpolated the short way round
    pub wraps: bool,
}

impl Channel {
    pub fn info(&self) -> ChannelInfo {
        use Channel::*;
        let (quantity, precision) = match self {
            Latitude | Longitude | HomeLatitude | HomeLongitude => (Quantity::Coordinate, 7),
            HeightAboveTakeoff | AltitudeMsl | VisionHeight | DistanceToHome | DistanceTraveled => {
                (Quantity::Length, 1)
            }
            ReturnHomeHeight | HeightLimit => (Quantity::Length, 0),
            Velocity(_) | HorizontalSpeed | VerticalSpeed | WindSpeed => (Quantity::Speed, 1),
            DirectionOfTravel | Attitude(_) | Gimbal(_) => (Quantity::Angle, 1),
            Battery(_, channel) => match channel {
                BatteryChannel::ChargeLevel => (Quantity::Percent, 0),
                BatteryChannel::Voltage => (Quantity::Voltage, 2),
                BatteryChannel::CellVoltage(_) | BatteryChannel::CellDeviation => {
                    (Quantity::Voltage, 3)
                }
                BatteryChannel::Current => (Quantity::Current, 1),
                BatteryChannel::Temperature => (Quantity::Temperature, 1),
                BatteryChannel::RemainingCapacity => (Quantity::Charge, 0),
                BatteryChannel::FlightTimeLeft | BatteryChannel::ReturnTime => {
                    (Quantity::Duration, 0)
                }
                BatteryChannel::ReturnCharge
                | BatteryChannel::LandCharge
                | BatteryChannel::LowWarning
                | BatteryChannel::CriticalWarning => (Quantity::Percent, 0),
            },
            Stick(_) => (Quantity::Percent, 2),
            Signal(_) => (Quantity::Percent, 0),
            Satellites | PositionQuality | NearbyAircraft => (Quantity::Count, 0),
            Rtk(RtkChannel::Satellites) => (Quantity::Count, 0),
            Rtk(_) => (Quantity::Length, 3),
            Obstacle(_) => (Quantity::Length, 1),
            Derived(self::Derived::Speed3d) => (Quantity::Speed, 1),
            Derived(self::Derived::BatteryPower) => (Quantity::Power, 0),
            Derived(self::Derived::EnergyUsed) => (Quantity::Energy, 2),
            Derived(self::Derived::HeightAboveGround | self::Derived::GroundHeight) => {
                (Quantity::Length, 1)
            }
            FlightMode | GoHomeStatus | MotorsOn | OnGround | GimbalMode | RemoteModeSwitch
            | PositionSource | RtkSolution | WindDirection | Flag(_) => (Quantity::State, 0),
        };
        let kind = if quantity == Quantity::State {
            ChannelKind::State
        } else {
            ChannelKind::Sampled
        };
        let wraps = matches!(
            self,
            DirectionOfTravel | Attitude(self::Angle::Yaw) | Gimbal(self::Angle::Yaw)
        );
        ChannelInfo {
            quantity,
            kind,
            precision,
            wraps,
        }
    }

    /// Stable id for commands and exports, in snake case: `height_above_takeoff`,
    /// `battery_1_cell_3_voltage`, `flag_compass_error`
    pub fn id(&self) -> String {
        let label = match self {
            Channel::Flag(_) => format!("flag {}", self.label()),
            Channel::Attitude(_) => format!("attitude {}", self.label()),
            Channel::Derived(_) => self.label().replace("3D", "3d"),
            _ => self.label(),
        };
        let mut id = String::new();
        let mut previous: Option<char> = None;
        for c in label.chars() {
            if c.is_alphanumeric() {
                // Words of the flags are in camel case: CompassError
                if c.is_uppercase() && previous.is_some_and(|p| p.is_lowercase()) {
                    id.push('_');
                }
                id.extend(c.to_lowercase());
            } else if !id.is_empty() && !id.ends_with('_') {
                id.push('_');
            }
            previous = Some(c);
        }
        id.trim_end_matches('_').to_owned()
    }

    /// Name shown to people, without the unit
    pub fn label(&self) -> String {
        use Channel::*;
        match self {
            Latitude => "Latitude".into(),
            Longitude => "Longitude".into(),
            HeightAboveTakeoff => "Height above takeoff".into(),
            AltitudeMsl => "Altitude".into(),
            VisionHeight => "Vision height".into(),
            Velocity(Axis::North) => "Velocity north".into(),
            Velocity(Axis::East) => "Velocity east".into(),
            HorizontalSpeed => "Horizontal speed".into(),
            VerticalSpeed => "Vertical speed".into(),
            DirectionOfTravel => "Direction of travel".into(),
            Attitude(angle) => format!("{angle:?}"),
            Gimbal(angle) => format!("Gimbal {}", format!("{angle:?}").to_lowercase()),
            HomeLatitude => "Home latitude".into(),
            HomeLongitude => "Home longitude".into(),
            DistanceToHome => "Distance to home".into(),
            DistanceTraveled => "Distance traveled".into(),
            ReturnHomeHeight => "Return home height".into(),
            HeightLimit => "Height limit".into(),
            Battery(id, channel) => {
                let channel = match channel {
                    BatteryChannel::ChargeLevel => "charge level".into(),
                    BatteryChannel::Voltage => "voltage".into(),
                    BatteryChannel::Current => "current".into(),
                    BatteryChannel::Temperature => "temperature".into(),
                    BatteryChannel::RemainingCapacity => "remaining capacity".into(),
                    BatteryChannel::CellVoltage(cell) => format!("cell {cell} voltage"),
                    BatteryChannel::CellDeviation => "cell deviation".into(),
                    BatteryChannel::FlightTimeLeft => "flight time left".into(),
                    BatteryChannel::ReturnTime => "time to return home".into(),
                    BatteryChannel::ReturnCharge => "charge to return home".into(),
                    BatteryChannel::LandCharge => "charge to land".into(),
                    BatteryChannel::LowWarning => "low warning".into(),
                    BatteryChannel::CriticalWarning => "critical warning".into(),
                };
                match id {
                    BatteryId::Total => format!("Battery {channel}"),
                    BatteryId::Pack(pack) => format!("Battery {pack} {channel}"),
                }
            }
            Stick(stick) => format!("{stick:?} stick"),
            Signal(Link::Uplink) => "Uplink signal".into(),
            Signal(Link::Downlink) => "Downlink signal".into(),
            Satellites => "Satellites".into(),
            PositionQuality => "Position quality".into(),
            Rtk(RtkChannel::LatitudeDeviation) => "RTK latitude deviation".into(),
            Rtk(RtkChannel::LongitudeDeviation) => "RTK longitude deviation".into(),
            Rtk(RtkChannel::AltitudeDeviation) => "RTK altitude deviation".into(),
            Rtk(RtkChannel::Satellites) => "RTK satellites".into(),
            WindSpeed => "Wind speed".into(),
            NearbyAircraft => "Nearby aircraft".into(),
            Obstacle(direction) => format!("Obstacle {}", format!("{direction:?}").to_lowercase()),
            FlightMode => "Flight mode".into(),
            GoHomeStatus => "Go home status".into(),
            MotorsOn => "Motors on".into(),
            OnGround => "On ground".into(),
            GimbalMode => "Gimbal mode".into(),
            RemoteModeSwitch => "Mode switch".into(),
            PositionSource => "Position source".into(),
            RtkSolution => "RTK solution".into(),
            WindDirection => "Wind direction".into(),
            Flag(flag) => format!("{flag:?}"),
            Derived(self::Derived::Speed3d) => "3D speed".into(),
            Derived(self::Derived::BatteryPower) => "Battery power".into(),
            Derived(self::Derived::EnergyUsed) => "Energy used".into(),
            Derived(self::Derived::HeightAboveGround) => "Height above ground".into(),
            Derived(self::Derived::GroundHeight) => "Ground height".into(),
        }
    }

    /// What it is, in a sentence for people: what its name leaves out
    pub fn description(&self) -> &'static str {
        use Channel::*;
        match self {
            Latitude | Longitude => {
                "Where the aircraft is, from its GNSS; empty without a position."
            }
            HeightAboveTakeoff => "How high the aircraft is above the point it took off from.",
            AltitudeMsl => "How high the aircraft is above sea level.",
            VisionHeight => {
                "The height over the ground measured by the downward sensors; empty out of their \
                 range."
            }
            Velocity(Axis::North) => "The speed toward the north, negative toward the south.",
            Velocity(Axis::East) => "The speed toward the east, negative toward the west.",
            HorizontalSpeed => "The speed over the ground.",
            VerticalSpeed => "The speed up, negative down.",
            DirectionOfTravel => {
                "Where the aircraft heads over the ground, clockwise from north; empty when it \
                 doesn't move."
            }
            Attitude(self::Angle::Pitch) => "The aircraft's nose up, negative down.",
            Attitude(self::Angle::Roll) => "The aircraft leaning right, negative left.",
            Attitude(self::Angle::Yaw) => "Where the aircraft's nose points, clockwise from north.",
            Gimbal(self::Angle::Pitch) => "The camera tilted up, negative down.",
            Gimbal(self::Angle::Roll) => "The camera leaning right, negative left.",
            Gimbal(self::Angle::Yaw) => "Where the camera points, clockwise from north.",
            HomeLatitude | HomeLongitude => {
                "The home point the aircraft returns to; it can move during a flight."
            }
            DistanceToHome => "How far the aircraft is from the home point, horizontally.",
            DistanceTraveled => "How far the aircraft flew since the start of the log.",
            ReturnHomeHeight => {
                "The height above the home point the aircraft climbs to before it returns, as set."
            }
            HeightLimit => "The height above takeoff the aircraft may not fly over, as set.",
            Battery(_, channel) => match channel {
                BatteryChannel::ChargeLevel => "The charge left, as the battery reports it.",
                BatteryChannel::Voltage => "The voltage of the whole battery.",
                BatteryChannel::Current => "The current drawn, positive when discharging.",
                BatteryChannel::Temperature => "The battery's temperature.",
                BatteryChannel::RemainingCapacity => "The charge left, in milliampere-hours.",
                BatteryChannel::CellVoltage(_) => "The voltage of one cell of the battery.",
                BatteryChannel::CellDeviation => {
                    "The voltage between the highest and the lowest cell: a high one means an \
                     unbalanced battery."
                }
                BatteryChannel::FlightTimeLeft => {
                    "The flight time left, as the aircraft estimates it."
                }
                BatteryChannel::ReturnTime => "The time the aircraft needs to return home.",
                BatteryChannel::ReturnCharge => "The charge the aircraft needs to return home.",
                BatteryChannel::LandCharge => "The charge the aircraft needs to land where it is.",
                BatteryChannel::LowWarning => "The charge of the low battery warning, as set.",
                BatteryChannel::CriticalWarning => {
                    "The charge of the critical battery warning, as set."
                }
            },
            Stick(self::Stick::Roll) => "The right stick, sideways: right positive.",
            Stick(self::Stick::Pitch) => "The right stick, up and down: forward positive.",
            Stick(self::Stick::Throttle) => "The left stick, up and down: up positive.",
            Stick(self::Stick::Yaw) => "The left stick, sideways: right positive.",
            Signal(Link::Uplink) => "The strength of the signal from the remote to the aircraft.",
            Signal(Link::Downlink) => "The strength of the signal from the aircraft to the remote.",
            Satellites => "The satellites the aircraft's GNSS uses.",
            PositionQuality => "How good the position is, from 0 (none) to 5.",
            Rtk(RtkChannel::Satellites) => "The satellites the RTK module uses.",
            Rtk(_) => "How precise the RTK position is: its standard deviation.",
            WindSpeed => "The wind's speed, as the aircraft estimates it.",
            NearbyAircraft => "The manned aircraft the drone receives by ADS-B, kilometers around.",
            Obstacle(_) => {
                "How far the nearest obstacle is on this side; empty out of the sensors' range."
            }
            FlightMode => "How the aircraft flies: with GNSS, sport, attitude, returning home…",
            GoHomeStatus => "Where the return home is at, while the aircraft returns.",
            MotorsOn => "Whether the motors turn.",
            OnGround => "Whether the aircraft stands on the ground.",
            GimbalMode => "How the camera follows the aircraft.",
            RemoteModeSwitch => "The position of the flight mode switch on the remote.",
            PositionSource => "Where the position comes from: GNSS, RTK, vision…",
            RtkSolution => "How the RTK position was solved: fixed, float, single…",
            WindDirection => "Where the wind comes from.",
            Flag(self::Flag::CompassError) => "The compass is disturbed or fails.",
            Flag(self::Flag::Vibrating) => "The aircraft vibrates too much.",
            Flag(self::Flag::OutOfLimit) => "The aircraft is past a limit set for it.",
            Flag(self::Flag::MotorBlocked) => "A motor is blocked.",
            Flag(self::Flag::NotEnoughForce) => "The motors can't give the thrust asked for.",
            Flag(self::Flag::LowBattery) => "The charge is under the low warning.",
            Flag(self::Flag::CriticalBattery) => "The charge is under the critical warning.",
            Flag(self::Flag::AvoidingObstacle) => "The aircraft is going around an obstacle.",
            Flag(self::Flag::Braking) => "The aircraft brakes before an obstacle.",
            Flag(self::Flag::NearDistanceLimit) => "The aircraft is near its distance limit.",
            Flag(self::Flag::NearHeightLimit) => "The aircraft is near its height limit.",
            Derived(self::Derived::Speed3d) => {
                "The speed horizontally and vertically together, computed from the log."
            }
            Derived(self::Derived::BatteryPower) => {
                "The power drawn from the battery, from its voltage and current."
            }
            Derived(self::Derived::EnergyUsed) => {
                "The energy drawn from the battery since the start of the log."
            }
            Derived(self::Derived::HeightAboveGround) => {
                "How high the aircraft is above the ground under it, from elevation data: an \
                 estimate, as good as that data."
            }
            Derived(self::Derived::GroundHeight) => {
                "How high the ground under the aircraft is above the ground it took off from, \
                 from elevation data."
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_snake_case() {
        assert_eq!(Channel::HeightAboveTakeoff.id(), "height_above_takeoff");
        assert_eq!(
            Channel::Battery(BatteryId::Pack(1), BatteryChannel::CellVoltage(3)).id(),
            "battery_1_cell_3_voltage"
        );
        assert_eq!(Channel::Flag(Flag::CompassError).id(), "flag_compass_error");
        assert_eq!(Channel::Attitude(Angle::Yaw).id(), "attitude_yaw");
        assert_eq!(Channel::Derived(Derived::Speed3d).id(), "3d_speed");
    }
}
