"""Ticket desk boarding policy for Valley Express."""


def can_board(train_station, passenger_station, stopped, doors_open, seats_free):
    return train_station == passenger_station and stopped
